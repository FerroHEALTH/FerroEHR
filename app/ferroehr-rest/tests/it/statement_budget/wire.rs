// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The bytes a request sends to `PostgreSQL` and receives from it (#6244),
//! counted by a relay between the server's pools and the database that
//! splits both directions into protocol messages and charges each one to the
//! statement it belongs to.
//!
//! A frontend message belongs to the statement its `Parse`, `Bind` or `Query`
//! names, up to the `Sync` (or the `Query`) that ends its group; a backend
//! message belongs to the oldest group still waiting for its
//! `ReadyForQuery`, since the server answers the groups in order. A
//! `NotificationResponse` is charged to the notifications, whenever it
//! arrives. The startup exchange of a new connection is charged to its own
//! line (PostgreSQL Frontend/Backend Protocol, §Message Flow and §Message
//! Formats). The exchanges of a connection are settled when a
//! `ReadyForQuery` reports it idle, one transaction at a time, and a
//! transaction that runs a statement no request sends (the session setup,
//! the frontier round, the sealer) is kept apart from the requests' bytes.
//!
//! What a request moves depends on the connection the pool hands it, so what
//! a connection does once is kept apart too: the preparation of a named
//! statement and the close of one its cache evicts, and the lone `Sync` of
//! the probe of a connection that sat idle (`PgPoolOptions::before_acquire`)
//! or of the ping sqlx sends as a connection goes back to its pool, which
//! [`super::paths`] counts as the release pings (#7533).
//! An instant is counted at its full microsecond width: the server writes
//! its fraction without the trailing zeros, so its width moves with the
//! clock. A `pg_snapshot` is counted at the width of `1:1:`: its text moves
//! with the cluster's xids and open transactions (#6462). No openEHR spec
//! governs the bytes a request moves: our own design.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use sqlx::postgres::{PgConnectOptions, PgSslMode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

/// The line the startup exchange of a connection is charged to.
pub(super) const STARTUP: &str = "(connection startup)";

/// The line the notifications are charged to.
pub(super) const NOTIFICATIONS: &str = "(notifications)";

/// What one statement moved.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Tally {
    /// The `Execute` and `Query` messages that ran it.
    pub(super) calls: u64,
    /// The bytes sent to the database.
    pub(super) sent: u64,
    /// The bytes received from the database.
    pub(super) received: u64,
}

impl Tally {
    /// Both directions together.
    pub(super) fn bytes(self) -> u64 {
        self.sent + self.received
    }

    fn add(&mut self, other: Self) {
        self.calls += other.calls;
        self.sent += other.sent;
        self.received += other.received;
    }
}

/// The group of a named statement's preparation, before its text.
const PREPARE: &str = "(prepare) ";

/// The group of a `Close` outside a statement's group: the close of a
/// statement the connection's cache evicted.
const CLOSE: &str = "(close)";

/// The group of a `Sync` outside a statement's group.
const SYNC: &str = "(sync)";

/// The line a unit of lone `Sync` messages, the pool's probe of an idle
/// connection or its ping on a release, is charged to.
const PROBE: &str = "(idle probe or release ping)";

/// The openings of the statements a request does not send: a new
/// connection's startup and session setup, the chainer's frontier round,
/// which copies the access log's search columns (its batch's bounds and rows
/// read before the indexing lock, #7235), the store's sealer, which
/// seals windows of the audit logs, and the access fence reconciler, which
/// the upkeep task runs once a second (`ferroehr::service::upkeep`) and a
/// request runs only when the party domain has a database of its own, never
/// over the one database [`super::wired`] serves, each on its own schedule. A
/// transaction (or a statement outside one) that runs any of them falls into
/// a request's window by timing, so its bytes are kept apart from the
/// requests' own ([`Ledger::background`]).
const BACKGROUND: [&str; 21] = [
    STARTUP,
    "SELECT pg_advisory_xact_lock(hashtext('audit.access_log_index'), 0)",
    "SELECT s.last_id, least(",
    "SELECT e.id AS chain_seq, e.content AS row_part, ",
    "SET search_path ",
    "SET statement_timeout ",
    "SET idle_in_transaction_session_timeout ",
    "SET client_connection_check_interval ",
    "SELECT last_id, window_no, encode(digest, 'hex') FROM audit.",
    "INSERT INTO audit.audit_event_seal ",
    "INSERT INTO audit.access_log_seal ",
    "UPDATE audit.audit_event_seal_state ",
    "UPDATE audit.access_log_seal_state ",
    "SELECT min(",
    "WITH x AS MATERIALIZED (SELECT pg_sequence_last_value(",
    "SELECT id, encode(content_digest, 'hex') FROM audit.access_log_entry WHERE id > ",
    "SELECT seq, encode(content_digest, 'hex') FROM audit.audit_event WHERE seq > ",
    "SELECT s.last_id FROM audit.access_log_index_state ",
    "SELECT DISTINCT p.digest FROM audit.access_log_entry ",
    "SELECT party.access_fence_epoch_moved()",
    "SELECT f.party_id, access_fence_digest(f.party_id), ",
];

/// What the relay moved, by the statement's text, its whitespace collapsed:
/// the requests' own bytes, and apart from them those of the transactions
/// that ran a [`BACKGROUND`] statement.
#[derive(Debug, Default)]
pub(super) struct Ledger {
    /// The requests' own bytes, by statement.
    pub(super) own: BTreeMap<String, Tally>,
    /// The bytes of the transactions that ran a background statement.
    pub(super) background: BTreeMap<String, Tally>,
}

impl Ledger {
    /// The requests' own statements together.
    pub(super) fn total(&self) -> Tally {
        let mut total = Tally::default();
        for tally in self.own.values() {
            total.add(*tally);
        }
        total
    }

    /// Adds `other` into this ledger.
    pub(super) fn merge(&mut self, other: &Self) {
        for (into, from) in [
            (&mut self.own, &other.own),
            (&mut self.background, &other.background),
        ] {
            for (statement, tally) in from {
                into.entry(statement.clone()).or_default().add(*tally);
            }
        }
    }

    /// Charges `unit`, the exchanges of one transaction or of one statement
    /// outside a transaction, to the requests' own bytes or, when it ran a
    /// [`BACKGROUND`] statement or only probed the connection, apart from
    /// them; a statement's preparation and an evicted statement's close go
    /// apart wherever they fall.
    fn settle(&mut self, unit: Vec<(String, Tally)>) {
        let apart = unit.iter().any(|(statement, _)| {
            BACKGROUND
                .iter()
                .any(|opening| statement.starts_with(opening))
        });
        let probe = unit.iter().all(|(statement, _)| statement == SYNC);
        for (statement, tally) in unit {
            let once = statement.starts_with(PREPARE) || statement == CLOSE;
            let (into, statement) = if probe {
                (&mut self.background, PROBE.to_owned())
            } else if apart || once {
                (&mut self.background, statement)
            } else {
                (&mut self.own, statement)
            };
            into.entry(statement).or_default().add(tally);
        }
    }
}

/// A relay in front of the database, and what it has counted since the last
/// [`Wire::take`].
#[derive(Debug)]
pub(super) struct Wire {
    at: SocketAddr,
    ledger: Arc<Mutex<Ledger>>,
}

impl Wire {
    /// Starts a relay to the server `upstream` connects to.
    pub(super) async fn start(upstream: &PgConnectOptions) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("the relay binds");
        let at = listener.local_addr().expect("the relay's address");
        let target = (upstream.get_host().to_owned(), upstream.get_port());
        let ledger = Arc::new(Mutex::new(Ledger::default()));
        let shared = Arc::clone(&ledger);
        let since = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();
        tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let server = TcpStream::connect((target.0.as_str(), target.1))
                    .await
                    .expect("the relay reaches the database");
                drop(client.set_nodelay(true));
                drop(server.set_nodelay(true));
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = server.into_split();
                let conn = Arc::new(Mutex::new(Conn::default()));
                tokio::spawn(frontend(
                    client_read,
                    server_write,
                    Arc::clone(&conn),
                    since.clone(),
                ));
                tokio::spawn(backend(
                    server_read,
                    client_write,
                    conn,
                    Arc::clone(&shared),
                    since.clone(),
                ));
            }
        });
        Self { at, ledger }
    }

    /// `options` pointed at the relay, without TLS, so the relay reads the
    /// messages.
    pub(super) fn options(&self, options: &PgConnectOptions) -> PgConnectOptions {
        options
            .clone()
            .host(&self.at.ip().to_string())
            .port(self.at.port())
            .ssl_mode(PgSslMode::Disable)
    }

    /// The URL `url` pointed at the relay, without TLS.
    pub(super) fn url(&self, url: &str) -> String {
        let mut url = url::Url::parse(url).expect("the database URL parses");
        url.set_host(Some(&self.at.ip().to_string()))
            .expect("a host");
        url.set_port(Some(self.at.port())).expect("a port");
        url.query_pairs_mut().append_pair("sslmode", "disable");
        url.into()
    }

    /// What the relay counted since the last call, and a fresh count.
    pub(super) fn take(&self) -> Ledger {
        std::mem::take(&mut *self.ledger.lock().unwrap())
    }
}

/// The protocol state of one relayed connection.
#[derive(Default)]
struct Conn {
    /// The text of each named prepared statement.
    named: BTreeMap<String, String>,
    /// The text of the last unnamed prepared statement.
    unnamed: String,
    /// The statement of the group being sent, once a message named it.
    group: Option<String>,
    /// What the group being sent has moved.
    sent: Tally,
    /// The groups sent and not yet answered by `ReadyForQuery`, oldest first.
    waiting: VecDeque<String>,
    /// The exchanges since the connection was last idle, settled into the
    /// ledger when a `ReadyForQuery` reports it idle again.
    unit: Vec<(String, Tally)>,
}

/// A NUL-terminated string at the start of `bytes`, and what follows it.
fn cstr(bytes: &[u8]) -> (String, &[u8]) {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    let rest = bytes.get(end + 1..).unwrap_or_default();
    (
        String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned(),
        rest,
    )
}

/// `statement` with its whitespace collapsed.
fn collapsed(statement: &str) -> String {
    statement.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The length a message header at the start of `buf` declares, from its
/// four length bytes at `at`, when they have arrived.
fn declared(buf: &[u8], at: usize) -> Option<usize> {
    let bytes: [u8; 4] = buf.get(at..at + 4)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(bytes)).ok()
}

/// The bytes of the statement and portal names the frontend message `kind`
/// with `body` carries: a connection numbers the statements it prepares in
/// its own order, so a name's width depends on the connection and is not
/// counted.
fn names(kind: u8, body: &[u8]) -> u64 {
    let width = |name: String| u64::try_from(name.len()).expect("a name length");
    match kind {
        b'P' | b'E' => width(cstr(body).0),
        b'B' => {
            let (portal, rest) = cstr(body);
            width(portal) + width(cstr(rest).0)
        }
        b'D' | b'C' => width(cstr(body.get(1..).unwrap_or_default()).0),
        _ => 0,
    }
}

/// The digits the instants in `bytes` leave out of their microseconds: each
/// UTC instant dated `since` or later, `YYYY-MM-DD` and `hh:mm:ss` joined by
/// `T` or a space and followed by `Z` or `+00`, counts as if its fraction
/// carried all six. An instant dated before `since` is a fixture's, the same
/// on every run.
fn narrowed(bytes: &[u8], since: &str) -> u64 {
    let digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    let is = |at: usize, byte: u8| bytes.get(at) == Some(&byte);
    let mut left_out = 0;
    let mut at = 0;
    while at + 19 <= bytes.len() {
        let shaped = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .iter()
            .all(|offset| digit(at + offset))
            && is(at + 4, b'-')
            && is(at + 7, b'-')
            && (is(at + 10, b'T') || is(at + 10, b' '))
            && is(at + 13, b':')
            && is(at + 16, b':');
        if !shaped {
            at += 1;
            continue;
        }
        let mut end = at + 19;
        let mut digits = 0;
        if is(end, b'.') {
            end += 1;
            while digit(end) {
                digits += 1;
                end += 1;
            }
        }
        let utc = is(end, b'Z') || (is(end, b'+') && is(end + 1, b'0') && is(end + 2, b'0'));
        let stamped = bytes
            .get(at..at + 10)
            .is_some_and(|date| date >= since.as_bytes());
        if utc && stamped && digits < 6 {
            left_out += if digits == 0 { 7 } else { 6 - digits };
        }
        at = end;
    }
    left_out
}

/// The width of the shortest `pg_snapshot` text, `1:1:`, at which every
/// snapshot a message carries is counted.
const SNAPSHOT_WIDTH: usize = 4;

/// Whether `value` is the text of a `pg_snapshot`: `xmin:xmax:xip,…`, each
/// running xid at or above `xmin` and below `xmax` (PostgreSQL docs,
/// "Snapshot Information Functions").
fn is_snapshot(value: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(value) else {
        return false;
    };
    let mut parts = text.splitn(3, ':');
    let (Some(xmin), Some(xmax), Some(xip)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let xid = |digits: &str| {
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| digits.parse::<u64>().ok())
            .flatten()
    };
    let (Some(xmin), Some(xmax)) = (xid(xmin), xid(xmax)) else {
        return false;
    };
    xmin <= xmax
        && (xip.is_empty()
            || xip
                .split(',')
                .all(|running| xid(running).is_some_and(|x| xmin <= x && x < xmax)))
}

/// The bytes the snapshots among the values of `message`, a `Bind` or a
/// `DataRow`, carry beyond [`SNAPSHOT_WIDTH`]: a snapshot's text grows with
/// the cluster's xids and with the transactions any session of the server
/// has open, which the request does not decide.
fn snapshot_excess(message: &[u8]) -> u64 {
    let kind = message.first().copied().unwrap_or_default();
    let body = message.get(5..).unwrap_or_default();
    let i16_at = |at: usize| {
        body.get(at..at + 2)
            .map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let mut at = match kind {
        b'B' => {
            let portal = body
                .iter()
                .position(|b| *b == 0)
                .map_or(body.len(), |end| end + 1);
            let name = body
                .get(portal..)
                .and_then(|rest| rest.iter().position(|b| *b == 0))
                .map_or(body.len(), |end| portal + end + 1);
            let Some(formats) = i16_at(name) else {
                return 0;
            };
            name + 2 + formats * 2
        }
        b'D' => 0,
        _ => return 0,
    };
    let Some(values) = i16_at(at) else { return 0 };
    at += 2;
    let mut excess = 0;
    for _ in 0..values {
        let Some(len) = body
            .get(at..at + 4)
            .map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        else {
            break;
        };
        at += 4;
        let Ok(len) = usize::try_from(len) else {
            continue;
        };
        if let Some(value) = body.get(at..at + len)
            && is_snapshot(value)
        {
            excess += u64::try_from(len.saturating_sub(SNAPSHOT_WIDTH)).expect("a width");
        }
        at += len;
    }
    excess
}

/// Relays the client's bytes to the database, adding each message to the
/// connection's exchanges.
async fn frontend(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    conn: Arc<Mutex<Conn>>,
    since: String,
) {
    let mut buf = Vec::new();
    let mut started = false;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let Ok(n) = from.read(&mut chunk).await else {
            return;
        };
        if n == 0 {
            drop(to.shutdown().await);
            return;
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        loop {
            if !started {
                let Some(len) = declared(&buf, 0) else { break };
                if buf.len() < len {
                    break;
                }
                buf.drain(..len);
                started = true;
                let mut conn = conn.lock().unwrap();
                conn.waiting.push_back(STARTUP.to_owned());
                conn.unit.push((
                    STARTUP.to_owned(),
                    Tally {
                        sent: u64::try_from(len).expect("a message length"),
                        ..Tally::default()
                    },
                ));
                continue;
            }
            let Some(len) = declared(&buf, 1) else { break };
            if buf.len() < len + 1 {
                break;
            }
            let message: Vec<u8> = buf.drain(..=len).collect();
            sent(&message, &mut conn.lock().unwrap(), &since);
        }
        if to
            .write_all(chunk.get(..n).unwrap_or_default())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// Adds the frontend message `message` (its type byte first) to the
/// connection's exchanges.
fn sent(message: &[u8], conn: &mut Conn, since: &str) {
    let kind = message.first().copied().unwrap_or_default();
    let body = message.get(5..).unwrap_or_default();
    let bytes = (u64::try_from(message.len()).expect("a message length")
        + narrowed(message, since))
    .saturating_sub(names(kind, body))
    .saturating_sub(snapshot_excess(message));
    match kind {
        b'p' => conn.unit.push((
            STARTUP.to_owned(),
            Tally {
                sent: bytes,
                ..Tally::default()
            },
        )),
        b'Q' => {
            let (query, _) = cstr(body);
            let query = collapsed(&query);
            conn.waiting.push_back(query.clone());
            conn.unit.push((
                query,
                Tally {
                    calls: 1,
                    sent: bytes,
                    received: 0,
                },
            ));
        }
        b'S' => {
            conn.sent.sent += bytes;
            let group = conn.group.take().unwrap_or_else(|| SYNC.to_owned());
            let tally = std::mem::take(&mut conn.sent);
            conn.unit.push((group.clone(), tally));
            conn.waiting.push_back(group);
        }
        _ => {
            match kind {
                b'P' => {
                    let (name, rest) = cstr(body);
                    let (query, _) = cstr(rest);
                    let query = collapsed(&query);
                    if name.is_empty() {
                        conn.unnamed.clone_from(&query);
                        conn.group = Some(query);
                    } else {
                        conn.named.insert(name, query.clone());
                        conn.group = Some(format!("{PREPARE}{query}"));
                    }
                }
                b'B' => {
                    let (_, rest) = cstr(body);
                    let (name, _) = cstr(rest);
                    let query = if name.is_empty() {
                        conn.unnamed.clone()
                    } else {
                        conn.named.get(&name).cloned().unwrap_or(name)
                    };
                    conn.group = Some(query);
                }
                b'C' if conn.group.is_none() => conn.group = Some(CLOSE.to_owned()),
                b'E' => conn.sent.calls += 1,
                _ => {}
            }
            conn.sent.sent += bytes;
        }
    }
}

/// Relays the database's bytes to the client, charging each message.
async fn backend(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    conn: Arc<Mutex<Conn>>,
    ledger: Arc<Mutex<Ledger>>,
    since: String,
) {
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let Ok(n) = from.read(&mut chunk).await else {
            return;
        };
        if n == 0 {
            drop(to.shutdown().await);
            return;
        }
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        while let Some(len) = declared(&buf, 1) {
            if buf.len() < len + 1 {
                break;
            }
            let kind = buf.first().copied().unwrap_or_default();
            // NOTE: PostgreSQL Frontend/Backend Protocol §ReadyForQuery, its one byte `I` says
            // the connection is idle, in no transaction.
            let idle = kind == b'Z' && buf.get(5) == Some(&b'I');
            let message: Vec<u8> = buf.drain(..=len).collect();
            let tally = Tally {
                received: (u64::try_from(message.len()).expect("a message length")
                    + narrowed(&message, &since))
                .saturating_sub(snapshot_excess(&message)),
                ..Tally::default()
            };
            let mut ledger = ledger.lock().unwrap();
            if kind == b'A' {
                ledger
                    .own
                    .entry(NOTIFICATIONS.to_owned())
                    .or_default()
                    .add(Tally { calls: 1, ..tally });
                continue;
            }
            let mut conn = conn.lock().unwrap();
            let group = conn
                .waiting
                .front()
                .cloned()
                .unwrap_or_else(|| "(unsolicited)".to_owned());
            conn.unit.push((group, tally));
            if kind == b'Z' {
                conn.waiting.pop_front();
            }
            if idle {
                ledger.settle(std::mem::take(&mut conn.unit));
            }
        }
        if to
            .write_all(chunk.get(..n).unwrap_or_default())
            .await
            .is_err()
        {
            return;
        }
    }
}

/// A snapshot bound or read back counts at the width of `1:1:` whatever its
/// xids, and a time of day, which shares its shape, is no snapshot.
#[test]
fn a_snapshot_counts_at_one_width() {
    let bind = |value: &[u8]| {
        let mut body = b"\0s1\0\0\x01\0\x01\0\x01".to_vec();
        body.extend_from_slice(&i32::try_from(value.len()).expect("a length").to_be_bytes());
        body.extend_from_slice(value);
        let mut message = vec![b'B'];
        message.extend_from_slice(
            &u32::try_from(body.len() + 4)
                .expect("a length")
                .to_be_bytes(),
        );
        message.extend_from_slice(&body);
        message
    };
    assert_eq!(snapshot_excess(&bind(b"780:780:")), 4);
    assert_eq!(
        snapshot_excess(&bind(b"1000780:1000790:1000781,1000785")),
        27
    );
    let narrow = bind(b"9:9:");
    let wide = bind(b"1000780:1000790:1000781,1000785");
    assert_eq!(
        narrow.len() - usize::try_from(snapshot_excess(&narrow)).expect("bytes"),
        wide.len() - usize::try_from(snapshot_excess(&wide)).expect("bytes"),
        "two snapshots count alike"
    );
    assert_eq!(snapshot_excess(&bind(b"12:30:00")), 0, "a time of day");
}

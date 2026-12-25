// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A relay to `PostgreSQL` that lets a server commit one version and holds
//! whatever it asks after that, until the test releases it.
//!
//! The relay knows the commit by the message `PostgreSQL` answers it with: the
//! `ReadyForQuery` that says a connection is idle again, after a statement that
//! writes to `version` and with no failure (PostgreSQL Frontend/Backend
//! Protocol, §Message Flow). The hold is in place before that message reaches
//! the server, so nothing the server asks because of its commit passes it,
//! whatever the speed of the machine. What is held was not sent, so it runs on
//! a snapshot taken after the release.
//!
//! Give the server under test the pool over the relay, and let everything else
//! reach the database directly.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::pg_message::{cstr, declared, next};

/// What the statement that commits a version holds.
const WRITES_A_VERSION: &str = "INSERT INTO version (";

/// How far the server has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// No version is committed.
    Before,
    /// A version is committed, and nothing was asked since.
    Committed,
    /// The server asked something after the commit, which is held.
    Asked,
    /// Everything passes.
    Released,
}

/// The relay and the pool over it; dropping it releases what it holds.
pub(crate) struct Held {
    /// The pool of the server under test.
    pub(crate) pool: PgPool,
    stage: Arc<watch::Sender<Stage>>,
}

impl Held {
    /// A relay to the database `direct` reaches.
    pub(crate) async fn over(direct: &PgPool) -> Self {
        let upstream = direct.connect_options();
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("the relay binds");
        let at = listener.local_addr().expect("the relay's address");
        let stage = Arc::new(watch::Sender::new(Stage::Before));
        let through = PgConnectOptions::clone(&upstream)
            .host(&at.ip().to_string())
            .port(at.port())
            .ssl_mode(PgSslMode::Disable);
        let pool = PgPoolOptions::new()
            .min_connections(0)
            .connect_lazy_with(through);
        tokio::spawn(relay(listener, upstream, Arc::clone(&stage)));
        Self { pool, stage }
    }

    /// Whether a version is committed.
    pub(crate) fn committed(&self) -> bool {
        *self.stage.borrow() >= Stage::Committed
    }

    /// Waits until the server asks something after its commit.
    pub(crate) async fn asked(&self) {
        self.stage
            .subscribe()
            .wait_for(|stage| *stage >= Stage::Asked)
            .await
            .expect("the relay holds its own stage");
    }

    /// Lets everything pass from now on.
    pub(crate) fn release(&self) {
        self.stage.send_replace(Stage::Released);
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.release();
    }
}

/// Returns at once before the commit, and after it once the test releases.
async fn pass(stage: &watch::Sender<Stage>) {
    stage.send_if_modified(|stage| {
        let after = *stage == Stage::Committed;
        if after {
            *stage = Stage::Asked;
        }
        after
    });
    stage
        .subscribe()
        .wait_for(|stage| matches!(stage, Stage::Before | Stage::Released))
        .await
        .expect("this side holds the sender");
}

/// Joins each connection `listener` accepts to one of its own to `upstream`.
async fn relay(
    listener: TcpListener,
    upstream: Arc<PgConnectOptions>,
    stage: Arc<watch::Sender<Stage>>,
) {
    while let Ok((client, _)) = listener.accept().await {
        let server = TcpStream::connect((upstream.get_host(), upstream.get_port()))
            .await
            .expect("the relay reaches the database");
        let (from_client, to_client) = client.into_split();
        let (from_server, to_server) = server.into_split();
        let sent = Arc::new(Mutex::new(Sent::default()));
        tokio::spawn(frontend(
            from_client,
            to_server,
            Arc::clone(&sent),
            Arc::clone(&stage),
        ));
        tokio::spawn(backend(from_server, to_client, sent, Arc::clone(&stage)));
    }
}

/// What one connection sent, as far as its commits need it.
#[derive(Debug, Default)]
struct Sent {
    /// The prepared statements that write a version, by name.
    writing: HashSet<String>,
    /// Whether the group being sent writes a version.
    writes: bool,
    /// Whether each group still waiting for its `ReadyForQuery` does.
    waiting: VecDeque<bool>,
}

impl Sent {
    /// Reads the frontend message `message`, its type byte first.
    fn read(&mut self, message: &[u8]) {
        let body = message.get(5..).unwrap_or_default();
        match message.first() {
            Some(b'P') => {
                let (name, rest) = cstr(body);
                if cstr(rest).0.contains(WRITES_A_VERSION) {
                    self.writing.insert(name);
                } else {
                    self.writing.remove(&name);
                }
            }
            Some(b'B') => {
                let (_portal, rest) = cstr(body);
                self.writes |= self.writing.contains(&cstr(rest).0);
            }
            Some(b'Q') => {
                let writes = cstr(body).0.contains(WRITES_A_VERSION);
                self.waiting.push_back(writes);
            }
            Some(b'S') => {
                let writes = std::mem::take(&mut self.writes);
                self.waiting.push_back(writes);
            }
            _ => {}
        }
    }
}

/// The transaction a connection is in, as `PostgreSQL` answers it.
#[derive(Debug, Default)]
struct Transaction {
    /// Whether it wrote a version.
    wrote: bool,
    /// Whether it failed or was rolled back.
    undone: bool,
}

impl Transaction {
    /// Reads the backend message `message`, its type byte first, and returns
    /// whether it ends a transaction that committed a version.
    fn commits(&mut self, message: &[u8], sent: &Mutex<Sent>) -> bool {
        let body = message.get(5..).unwrap_or_default();
        match message.first() {
            Some(b'E') => self.undone = true,
            Some(b'C') if cstr(body).0 == "ROLLBACK" => self.undone = true,
            Some(b'Z') => {
                let group = sent.lock().expect("no reader panics").waiting.pop_front();
                self.wrote |= group.unwrap_or_default();
                if body == b"I" {
                    let ended = std::mem::take(self);
                    return ended.wrote && !ended.undone;
                }
            }
            _ => {}
        }
        false
    }
}

/// Forwards what the server asks, each part once [`pass`] lets it.
async fn frontend(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    sent: Arc<Mutex<Sent>>,
    stage: Arc<watch::Sender<Stage>>,
) {
    let (mut buf, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    let mut started = false;
    while let Ok(read @ 1..) = from.read(&mut part).await {
        pass(&stage).await;
        let part = part.get(..read).expect("no more is read than fits");
        buf.extend_from_slice(part);
        // The startup message alone has no type byte.
        if !started
            && let Some(len) = declared(&buf, 0)
            && buf.len() >= len
        {
            buf.drain(..len);
            started = true;
        }
        while started && let Some(message) = next(&mut buf) {
            sent.lock().expect("no reader panics").read(&message);
        }
        if to.write_all(part).await.is_err() {
            return;
        }
    }
}

/// Forwards what `PostgreSQL` answers, and sets the hold before the message
/// that tells the server of its commit.
async fn backend(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    sent: Arc<Mutex<Sent>>,
    stage: Arc<watch::Sender<Stage>>,
) {
    let (mut buf, mut part) = (Vec::new(), vec![0; 64 * 1024]);
    let mut transaction = Transaction::default();
    while let Ok(read @ 1..) = from.read(&mut part).await {
        let part = part.get(..read).expect("no more is read than fits");
        buf.extend_from_slice(part);
        while let Some(message) = next(&mut buf) {
            if transaction.commits(&message, &sent) {
                stage.send_if_modified(|stage| {
                    let first = *stage == Stage::Before;
                    if first {
                        *stage = Stage::Committed;
                    }
                    first
                });
            }
        }
        if to.write_all(part).await.is_err() {
            return;
        }
    }
}

/// One message: its type byte, its length and `body`.
fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 4).expect("a length");
    [&[kind][..], &len.to_be_bytes(), body].concat()
}

/// Only the end of a transaction that wrote a version and kept it is a commit.
#[test]
fn a_commit_is_the_idle_answer_to_a_kept_write() {
    let sent = Mutex::new(Sent::default());
    let send = |kind: u8, body: &[u8]| sent.lock().expect("a lock").read(&message(kind, body));
    let mut transaction = Transaction::default();
    let mut answer = |kind: u8, body: &[u8]| transaction.commits(&message(kind, body), &sent);
    let write = b"s1\0WITH v AS ( INSERT INTO version (vo_id) SELECT 1) SELECT 1\0\0\0";
    assert!(!answer(b'Z', b"I"), "the startup exchange");

    send(b'P', b"s0\0SELECT vo_id FROM version\0\0\0");
    send(b'B', b"\0s0\0");
    send(b'S', b"");
    assert!(!answer(b'Z', b"I"), "a read");

    send(b'P', write);
    send(b'S', b"");
    assert!(!answer(b'Z', b"I"), "the preparation of the write");
    send(b'B', b"\0s1\0");
    send(b'S', b"");
    assert!(!answer(b'C', b"SELECT 1\0"), "its answer");
    assert!(answer(b'Z', b"I"), "its commit");

    send(b'B', b"\0s1\0");
    send(b'S', b"");
    assert!(!answer(b'E', b"SERROR\0\0"), "a refused write");
    assert!(!answer(b'Z', b"I"), "nothing was committed");

    send(b'Q', b"BEGIN\0");
    assert!(!answer(b'Z', b"T"), "a transaction opens");
    send(b'B', b"\0s1\0");
    send(b'S', b"");
    assert!(!answer(b'Z', b"T"), "a write inside it");
    send(b'Q', b"COMMIT\0");
    assert!(!answer(b'C', b"COMMIT\0"), "the answer to the commit");
    assert!(answer(b'Z', b"I"), "the commit of the transaction");

    send(b'Q', b"BEGIN\0");
    assert!(!answer(b'Z', b"T"), "a transaction opens");
    send(b'B', b"\0s1\0");
    send(b'S', b"");
    assert!(!answer(b'Z', b"T"), "a write inside it");
    send(b'Q', b"ROLLBACK\0");
    assert!(!answer(b'C', b"ROLLBACK\0"), "a write rolled back");
    assert!(!answer(b'Z', b"I"), "nothing was committed");
}

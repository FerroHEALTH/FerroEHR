// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A policy listener whose connection stays open and carries nothing, against
//! a real `PostgreSQL`: the session goes through a proxy that stops forwarding
//! without closing anything, and the case itself ends each wait of the
//! listener. No openEHR spec governs the process model: our own design (#8944).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use ferroehr::db::domain::Domain;
use ferroehr::ids::EhrId;
use ferroehr::policy_register::listen::{Dropping, Listened, Listeners, Subscriber};
use ferroehr::policy_register::pace::{Pace, Wait, Waiting};
use ferroehr::service::FerroEhrService;
use ferroehr::telemetry::indicators::PolicyListenersHealth;
use ferrohealth_health::document::State;
use ferrohealth_health::registry::HealthIndicator;
use sqlx::PgPool;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tracing_subscriber::layer::SubscriberExt as _;

/// The longest a case waits for something that has to happen.
const AT_MOST: Duration = Duration::from_secs(10);

/// What a [`Proxy`] does with the bytes it is given.
#[derive(Debug, Clone, Copy, Default)]
struct Line {
    /// The cuts so far: a connection made before the newest carries nothing
    /// again, also once the line is back.
    cuts: u32,
    /// Whether a new connection is accepted and carries nothing.
    dark: bool,
}

/// A TCP proxy before the database that can stop forwarding without closing a
/// connection, as a firewall that drops a flow does.
struct Proxy {
    port: u16,
    line: watch::Sender<Line>,
}

impl Proxy {
    /// A proxy before the database of `pool`.
    async fn before(pool: &PgPool) -> Self {
        let options = pool.connect_options();
        let database = (options.get_host().to_owned(), options.get_port());
        let accepting = TcpListener::bind(("127.0.0.1", 0)).await.expect("a port");
        let port = accepting.local_addr().expect("the port").port();
        let line = watch::Sender::new(Line::default());
        let watched = line.clone();
        tokio::spawn(async move {
            let mut unanswered = Vec::new();
            while let Ok((client, _)) = accepting.accept().await {
                let now = *watched.borrow();
                if now.dark {
                    unanswered.push(client);
                    continue;
                }
                let server = TcpStream::connect((database.0.as_str(), database.1))
                    .await
                    .expect("the database accepts the proxy");
                let (from_client, to_client) = client.into_split();
                let (from_server, to_server) = server.into_split();
                tokio::spawn(carry(from_client, to_server, watched.subscribe(), now.cuts));
                tokio::spawn(carry(from_server, to_client, watched.subscribe(), now.cuts));
            }
        });
        Self { port, line }
    }

    /// Stops forwarding, and closes nothing.
    fn cut(&self) {
        self.line.send_modify(|line| {
            line.cuts += 1;
            line.dark = true;
        });
    }

    /// Forwards the connections made from now on.
    fn restore(&self) {
        self.line.send_modify(|line| line.dark = false);
    }

    /// Starts one session through this proxy for `listened`, timed by `pace`.
    fn listen(&self, pool: &PgPool, listened: &[Arc<Listened>], pace: &Arc<Fired>) {
        let options = (*pool.connect_options()).clone();
        let timed: Arc<dyn Pace> = Arc::<Fired>::clone(pace);
        Listeners::on(options.host("127.0.0.1").port(self.port), listened)
            .paced(timed)
            .spawn();
    }
}

/// Carries `from` to `to` until the line is cut more than `cuts` times, and
/// holds both open from then on.
async fn carry(
    mut from: OwnedReadHalf,
    mut to: OwnedWriteHalf,
    mut line: watch::Receiver<Line>,
    cuts: u32,
) {
    let mut bytes = vec![0; 8192];
    loop {
        let read = tokio::select! {
            biased;
            _ = line.wait_for(|line| line.cuts > cuts) => None,
            read = from.read(&mut bytes) => Some(read.unwrap_or(0)),
        };
        let Some(read) = read else {
            return std::future::pending().await;
        };
        if read == 0 || to.write_all(&bytes[..read]).await.is_err() {
            return;
        }
    }
}

/// The waits of a listener, each ended by the case.
#[derive(Debug, Default)]
struct Fired {
    /// Every wait started, in order.
    started: watch::Sender<Vec<Wait>>,
    /// The places in `started` of the waits that are over.
    over: watch::Sender<BTreeSet<usize>>,
}

impl Pace for Fired {
    fn wait(&self, wait: Wait) -> Waiting {
        let mut place = 0;
        self.started.send_modify(|started| {
            place = started.len();
            started.push(wait);
        });
        let mut over = self.over.subscribe();
        Box::pin(async move {
            if over.wait_for(|over| over.contains(&place)).await.is_err() {
                std::future::pending::<()>().await;
            }
        })
    }
}

impl Fired {
    /// The place of the first wait from `from` on that `is` one looked for,
    /// once it has started.
    async fn started(&self, from: usize, what: &str, is: impl Fn(Wait) -> bool) -> usize {
        let mut started = self.started.subscribe();
        let find = |started: &Vec<Wait>| (from..started.len()).find(|n| is(started[*n]));
        let found = tokio::time::timeout(AT_MOST, started.wait_for(|all| find(all).is_some()))
            .await
            .unwrap_or_else(|_| panic!("the listener never waits {what}"))
            .expect("the waits are recorded");
        find(&found).expect("the wait was found")
    }

    /// Ends the next wait `wait` from `from` on; the place after it.
    async fn end(&self, from: usize, wait: Wait) -> usize {
        let what = format!("{wait:?}");
        let place = self.started(from, &what, |started| started == wait).await;
        self.over.send_modify(|over| {
            over.insert(place);
        });
        place + 1
    }

    /// The pause before the next attempt from `from` on, not ended, and its
    /// place.
    async fn pause(&self, from: usize) -> (usize, Duration) {
        let place = self
            .started(from, "to connect again", |w| matches!(w, Wait::Retry(_)))
            .await;
        match self.started.borrow()[place] {
            Wait::Retry(pause) => (place, pause),
            other => panic!("{other:?} is no pause"),
        }
    }
}

/// Waits until `holds`, at most [`AT_MOST`], naming `what` on a timeout.
async fn wait_until(holds: impl Fn() -> bool, what: &str) {
    tokio::time::timeout(AT_MOST, async {
        while !holds() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}: timed out"));
}

/// Moves the subject of `ehr_id` to `subject` and announces it, in one
/// transaction on the database itself.
async fn move_subject(pool: &PgPool, ehr_id: EhrId, subject: &str) {
    let mut tx = pool.begin().await.expect("a transaction");
    sqlx::query(
        "UPDATE clinical.ehr SET subject_id = $1, subject_namespace = 'demographic' WHERE id = $2",
    )
    .bind(subject)
    .bind(ehr_id)
    .execute(&mut *tx)
    .await
    .expect("the subject moves");
    sqlx::query("SELECT pg_notify('ferroehr_ehr_access', $1::text)")
        .bind(ehr_id)
        .execute(&mut *tx)
        .await
        .expect("the change is announced");
    tx.commit().await.expect("the change commits");
}

/// The subject `svc` judges `ehr_id` on.
async fn judged_on(svc: &FerroEhrService, ehr_id: EhrId) -> Option<String> {
    let entry = svc
        .ehr_access_entry(ehr_id)
        .await
        .expect("the access facts are read");
    entry.subject.as_ref().map(|subject| subject.id.clone())
}

/// Every copy of `svc` that listens.
fn copies(svc: &FerroEhrService) -> Vec<Arc<Listened>> {
    svc.policy_listeners().into_iter().map(|(_, l)| l).collect()
}

/// A connection that stays open and carries nothing is found by the first
/// unanswered check: the health indicator names the listeners and the next
/// read sees a change the listener was never told of.
#[tokio::test]
async fn a_silent_connection_is_found_and_the_store_is_read() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let (pool, pace) = (db.pool(), Arc::new(Fired::default()));
    let proxy = Proxy::before(&pool).await;
    let copies = copies(&svc);
    proxy.listen(&pool, &copies, &pace);
    wait_until(|| copies.iter().all(|l| l.is_listening()), "all listen").await;
    move_subject(&pool, ehr_id, "before").await;
    let heard = svc.ehr_access_listened().notified_after(0, AT_MOST).await;
    assert!(heard, "the line carries the first change");
    assert_eq!(judged_on(&svc, ehr_id).await.as_deref(), Some("before"));

    proxy.cut();
    move_subject(&pool, ehr_id, "after").await;
    let at = pace.end(0, Wait::FirstCheck).await;
    pace.end(at, Wait::Answer).await;
    wait_until(|| copies.iter().all(|l| !l.is_listening()), "all are lost").await;

    let health = PolicyListenersHealth::new(svc.policy_listeners());
    let lost = health.check().await;
    assert_eq!(lost.state(), State::Degraded, "{:?}", lost.detail());
    assert!(lost.detail().is_some_and(|d| d.contains("ehr_access")));
    assert_eq!(judged_on(&svc, ehr_id).await.as_deref(), Some("after"));
    assert!(copies.iter().all(|l| l.losses() == 1), "one loss each");
}

/// What a copy was told to drop, and whether it counted as listened to then.
#[derive(Debug, Default)]
struct Told {
    copy: OnceLock<Arc<Listened>>,
    trusted_at_reset: Mutex<Vec<bool>>,
}

impl Subscriber for Told {
    fn notified<'a>(&'a self, _payload: &'a str) -> Dropping<'a> {
        Box::pin(std::future::ready(()))
    }

    fn reset(&self) -> Dropping<'_> {
        let trusted = self.copy.get().is_some_and(|copy| copy.is_listening());
        self.trusted_at_reset
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(trusted);
        Box::pin(std::future::ready(()))
    }
}

/// A listener is back only once it holds its channels again and every copy
/// made before is gone: a change committed while the connection was dead is
/// in the first read after it, and no copy is dropped while it is trusted.
#[tokio::test]
async fn a_listener_is_back_only_with_its_copies_gone() {
    let (db, svc) = crate::fixtures::service().await;
    let ehr_id = crate::fixtures::create_ehr(&svc).await;
    let (pool, pace) = (db.pool(), Arc::new(Fired::default()));
    let proxy = Proxy::before(&pool).await;
    let told = Arc::new(Told::default());
    let subscriber: Arc<dyn Subscriber> = Arc::<Told>::clone(&told);
    let watched = Arc::new(Listened::with_subscriber(
        "ferroehr_test_told",
        Domain::Clinical,
        subscriber,
    ));
    told.copy.set(Arc::clone(&watched)).expect("set once");
    let mut listened = copies(&svc);
    listened.push(watched);
    proxy.listen(&pool, &listened, &pace);
    wait_until(|| listened.iter().all(|l| l.is_listening()), "all listen").await;
    move_subject(&pool, ehr_id, "before").await;
    let heard = svc.ehr_access_listened().notified_after(0, AT_MOST).await;
    assert!(heard, "the line carries the first change");
    assert_eq!(judged_on(&svc, ehr_id).await.as_deref(), Some("before"));

    proxy.cut();
    move_subject(&pool, ehr_id, "while dead").await;
    let at = pace.end(0, Wait::FirstCheck).await;
    let at = pace.end(at, Wait::Answer).await;
    let at = pace.end(at, Wait::Retry(Duration::from_secs(1))).await;
    let at = pace.end(at, Wait::Connect).await;
    let (at, _) = pace.pause(at).await;
    let down = listened.iter().all(|l| !l.is_listening());
    assert!(down, "an attempt that carries nothing brings nothing back");

    proxy.restore();
    pace.end(at, Wait::Retry(Duration::from_secs(2))).await;
    wait_until(|| listened.iter().all(|l| l.is_listening()), "all are back").await;
    let health = PolicyListenersHealth::new(svc.policy_listeners());
    assert_eq!(health.check().await.state(), State::Up);
    assert_eq!(judged_on(&svc, ehr_id).await.as_deref(), Some("while dead"));
    let trusted = told.trusted_at_reset.lock().expect("the resets").clone();
    assert_eq!(trusted, [false; 3], "connected, lost and back");

    let seen = svc.ehr_access_listened().notifications();
    move_subject(&pool, ehr_id, "after").await;
    let heard = svc
        .ehr_access_listened()
        .notified_after(seen, AT_MOST)
        .await;
    assert!(heard, "the new connection carries the next change");
    assert_eq!(judged_on(&svc, ehr_id).await.as_deref(), Some("after"));
}

/// The pauses between attempts grow while no check is answered, also when
/// each attempt connects, and start again at the first answered check.
#[tokio::test]
async fn a_database_slow_for_long_is_connected_to_less_and_less() {
    let (db, svc) = crate::fixtures::service().await;
    let (pool, pace) = (db.pool(), Arc::new(Fired::default()));
    let proxy = Proxy::before(&pool).await;
    let copies = copies(&svc);
    proxy.listen(&pool, &copies, &pace);
    let (mut at, mut pauses) = (0, Vec::new());
    for _ in 0..5 {
        // The wait for the first check starts once the session listens.
        at = pace
            .started(at, "for a first check", |w| w == Wait::FirstCheck)
            .await;
        proxy.cut();
        at = pace.end(at, Wait::FirstCheck).await;
        at = pace.end(at, Wait::Answer).await;
        let (place, pause) = pace.pause(at).await;
        pauses.push(pause.as_secs());
        proxy.restore();
        at = pace.end(place, Wait::Retry(pause)).await;
    }
    assert_eq!(pauses, [1, 2, 4, 8, 8]);

    at = pace.end(at, Wait::FirstCheck).await;
    at = pace
        .started(at, "for a next check", |w| w == Wait::NextCheck)
        .await;
    assert!(copies.iter().all(|l| l.is_listening() && l.losses() == 5));
    proxy.cut();
    at = pace.end(at, Wait::NextCheck).await;
    at = pace.end(at, Wait::Answer).await;
    assert_eq!(pace.pause(at).await.1, Duration::from_secs(1));
}

/// A session that holds fewer channels than it was asked to hears nothing of
/// the others, so its check finds it lost.
#[tokio::test]
async fn a_session_that_misses_a_channel_is_lost_at_its_check() {
    // NOTE: PostgreSQL 18 §4.1.1, identifiers: names are cut to 63 bytes, so both are one channel.
    const ONE: &str = "ferroehr_test_0123456789_0123456789_0123456789_0123456789_0123456789_one";
    const TWO: &str = "ferroehr_test_0123456789_0123456789_0123456789_0123456789_0123456789_two";
    let (db, _svc) = crate::fixtures::service().await;
    let (pool, pace) = (db.pool(), Arc::new(Fired::default()));
    let proxy = Proxy::before(&pool).await;
    let copies = [ONE, TWO].map(|name| Arc::new(Listened::new(name, Domain::Clinical)));
    proxy.listen(&pool, &copies, &pace);
    wait_until(|| copies.iter().all(|l| l.is_listening()), "both listen").await;
    let at = pace.end(0, Wait::FirstCheck).await;
    pace.pause(at).await;
    assert!(copies.iter().all(|l| !l.is_listening() && l.losses() == 1));
}

/// The level and message of each event of the listener.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<(tracing::Level, String)>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Lines {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _context: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Message(String);
        impl tracing::field::Visit for Message {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        if event.metadata().target() == "ferroehr::policy_register::listen" {
            let mut message = Message(String::new());
            event.record(&mut message);
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((*event.metadata().level(), message.0));
        }
    }
}

/// A loss and the return from it are one line each, whatever failed between.
#[tokio::test]
async fn a_loss_and_its_end_are_one_log_line_each() {
    let (db, svc) = crate::fixtures::service().await;
    let (pool, pace) = (db.pool(), Arc::new(Fired::default()));
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let proxy = Proxy::before(&pool).await;
    proxy.listen(&pool, &copies(&svc), &pace);
    let at = pace
        .started(0, "for a first check", |w| w == Wait::FirstCheck)
        .await;
    proxy.cut();
    let mut at = pace.end(at, Wait::FirstCheck).await;
    at = pace.end(at, Wait::Answer).await;
    for seconds in [1, 2] {
        at = pace
            .end(at, Wait::Retry(Duration::from_secs(seconds)))
            .await;
        at = pace.end(at, Wait::Connect).await;
    }
    let (at, pause) = pace.pause(at).await;
    proxy.restore();
    let at = pace.end(at, Wait::Retry(pause)).await;
    pace.started(at, "for a first check", |w| w == Wait::FirstCheck)
        .await;
    let told: Vec<_> = lines.0.lock().expect("the lines").clone();
    let told: Vec<_> = told
        .iter()
        .filter(|(level, _)| *level != tracing::Level::DEBUG)
        .map(|(level, message)| (*level, message.as_str()))
        .collect();
    assert_eq!(
        told,
        [
            (tracing::Level::WARN, "the policy listener failed"),
            (tracing::Level::INFO, "the policy listener listens again"),
        ]
    );
}

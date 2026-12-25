// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A relay to the database that lets a server commit one version and sends
//! nothing it asks after that, until the test releases it.
//!
//! What a server asks after its commit is a statement it sends once it has read
//! the commit's answer, so it is held whatever the speed of the machine, and it
//! runs on a snapshot taken after the release. Give the server under test a pool
//! of its own over the relay, and let everything else reach the database
//! directly.

use std::net::SocketAddr;
use std::sync::Arc;

use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, watch};
use uuid::Uuid;

/// The relay, and the pool over it.
pub(crate) struct Held {
    /// The pool of the server under test.
    pub(crate) pool: PgPool,
    hold: Arc<Hold>,
}

/// The point the relay stops at.
struct Hold {
    /// A pool that reaches the database directly.
    direct: PgPool,
    vo_id: Uuid,
    trunk_version: i32,
    reached: Notify,
    released: watch::Sender<bool>,
}

impl Held {
    /// A relay to the database of `direct` that stops once version
    /// `trunk_version` of `vo_id` is committed.
    pub(crate) async fn after(direct: PgPool, vo_id: Uuid, trunk_version: i32) -> Self {
        let upstream = direct.connect_options();
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .expect("the relay binds");
        let at = listener.local_addr().expect("the relay's address");
        let hold = Arc::new(Hold {
            direct,
            vo_id,
            trunk_version,
            reached: Notify::new(),
            released: watch::Sender::new(false),
        });
        let pool = PgPoolOptions::new()
            .min_connections(0)
            .connect_lazy_with(through(&upstream, at));
        tokio::spawn(relay(listener, upstream, Arc::clone(&hold)));
        Self { pool, hold }
    }

    /// Waits until the version is committed and the server asks something more.
    pub(crate) async fn reached(&self) {
        self.hold.reached.notified().await;
    }

    /// Lets everything through from now on.
    pub(crate) fn release(&self) {
        self.hold.released.send_replace(true);
    }
}

impl Hold {
    /// Returns at once before the commit, and after it once released.
    async fn pass(&self) {
        let committed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM version WHERE vo_id = $1 AND trunk_version = $2)",
        )
        .bind(self.vo_id)
        .bind(self.trunk_version)
        .fetch_one(&self.direct)
        .await
        .expect("the versions read");
        if committed {
            self.reached.notify_one();
            self.released
                .subscribe()
                .wait_for(|released| *released)
                .await
                .expect("the hold outlives its connections");
        }
    }
}

/// `upstream` pointed at the relay, without TLS.
fn through(upstream: &PgConnectOptions, at: SocketAddr) -> PgConnectOptions {
    upstream
        .clone()
        .host(&at.ip().to_string())
        .port(at.port())
        .ssl_mode(PgSslMode::Disable)
}

/// Joins each connection `listener` accepts to one of its own to `upstream`.
async fn relay(listener: TcpListener, upstream: PgConnectOptions, hold: Arc<Hold>) {
    while let Ok((client, _)) = listener.accept().await {
        let server = TcpStream::connect((upstream.get_host(), upstream.get_port()))
            .await
            .expect("the relay reaches the database");
        let (from_client, mut to_client) = client.into_split();
        let (mut from_server, to_server) = server.into_split();
        tokio::spawn(asked(from_client, to_server, Arc::clone(&hold)));
        tokio::spawn(async move { tokio::io::copy(&mut from_server, &mut to_client).await });
    }
}

/// Forwards what a client asks, each part as `hold` lets it pass.
async fn asked(mut client: OwnedReadHalf, mut server: OwnedWriteHalf, hold: Arc<Hold>) {
    let mut part = vec![0; 16 * 1024];
    while let Ok(read) = client.read(&mut part).await
        && read > 0
    {
        hold.pass().await;
        let sent = part.get(..read).expect("no more is read than fits");
        if server.write_all(sent).await.is_err() {
            return;
        }
    }
}

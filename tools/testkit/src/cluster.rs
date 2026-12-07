// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A test cluster: its server, its reusable container and its migrated
//! template, each resolved once per test process. The shared server is
//! [`SHARED`]; the isolated cluster is `crate::isolated`'s (#7198). No openEHR
//! spec governs test infrastructure: our own design.

use sqlx::Connection as _;
use testcontainers::ContainerAsync;
use testcontainers_modules::postgres::Postgres;
use tokio::sync::OnceCell;

use crate::seeded::Source;
use crate::{
    TestDb, TestkitError, connect_ready, ensure_template, provision, resolve_server_url,
    startup_sweep,
};

/// One test cluster: the server `env` names or the reusable container
/// `name`, and its migrated template, each resolved once per test process.
pub(crate) struct Cluster {
    env: &'static str,
    name: &'static str,
    /// The admin DSN, with the readiness wait and the startup sweep done.
    server: OnceCell<String>,
    /// The container guard, kept only so the handle lives for the process
    /// (`ReuseDirective::Always` means dropping it never stops the container).
    container: OnceCell<ContainerAsync<Postgres>>,
    /// The template database name, ensured once per test process (and, via
    /// the advisory lock inside, once per server across processes).
    template: OnceCell<String>,
}

impl Cluster {
    /// The cluster of the server `env` names, else of the container `name`.
    pub(crate) const fn new(env: &'static str, name: &'static str) -> Self {
        Self {
            env,
            name,
            server: OnceCell::const_new(),
            container: OnceCell::const_new(),
            template: OnceCell::const_new(),
        }
    }

    /// The admin DSN, acquired once per test process, including the
    /// readiness wait and the startup sweep.
    pub(crate) async fn server(&'static self) -> Result<&'static str, TestkitError> {
        self.server
            .get_or_try_init(|| async {
                let url = resolve_server_url(self.env, &self.container, self.name).await?;
                let mut admin = connect_ready(&url).await?;
                startup_sweep(&mut admin).await;
                drop(admin.close().await);
                Ok(url)
            })
            .await
            .map(String::as_str)
    }

    /// The migrated template, built under its advisory lock when absent.
    pub(crate) async fn template(&'static self) -> Result<&'static str, TestkitError> {
        let server = self.server().await?;
        let template = self.template.get_or_try_init(|| ensure_template(server));
        template.await.map(String::as_str)
    }

    /// A fresh clone of the migrated template.
    pub(crate) async fn db(&'static self) -> Result<TestDb, TestkitError> {
        let (server, template) = (self.server().await?, self.template().await?);
        provision(server, Source::Migrated(template)).await
    }
}

/// The shared server every test but the isolated cluster's uses.
pub(crate) static SHARED: Cluster = Cluster::new(crate::ENV_URL, crate::CONTAINER_NAME);

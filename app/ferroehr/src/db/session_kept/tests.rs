// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

use std::cell::RefCell;

use super::{Address, CLIENTS, Session, SessionError, kept, preparing, serving, verify};
use crate::db::domain::Domain;
use crate::db::{DbConfig, DbError, PreparationCredential, PreparationGroup};
use ferrohealth_secret::secret_url::SecretUrl;

/// The server connections the clients of one process share, each with the mark
/// set on it, and the one the next statement runs on.
struct Server {
    connections: Vec<Option<String>>,
    next: usize,
    in_turn: bool,
}

/// A client whose statements run on whichever connection is next.
struct Client<'a>(&'a RefCell<Server>);

impl Client<'_> {
    fn run<T>(&self, statement: impl FnOnce(&mut Option<String>) -> T) -> T {
        let mut server = self.0.borrow_mut();
        let at = server.next;
        if server.in_turn {
            server.next = (at + 1) % server.connections.len();
        }
        statement(&mut server.connections[at])
    }
}

impl Session for Client<'_> {
    fn mark(&mut self, mark: &str) -> impl Future<Output = Result<(), sqlx::Error>> {
        self.run(|setting| *setting = Some(mark.to_owned()));
        std::future::ready(Ok(()))
    }

    fn marked(&mut self) -> impl Future<Output = Result<Option<String>, sqlx::Error>> {
        std::future::ready(Ok(self.run(|setting| setting.clone())))
    }
}

fn server(connections: usize, in_turn: bool) -> RefCell<Server> {
    RefCell::new(Server {
        connections: vec![None; connections],
        next: 0,
        in_turn,
    })
}

/// What the check says of `clients` clients spread over `servers` in turn.
async fn spread(servers: &[RefCell<Server>], clients: usize) -> bool {
    let mut held: Vec<Client<'_>> = servers.iter().cycle().take(clients).map(Client).collect();
    kept(&mut held).await.expect("the stub answers")
}

#[tokio::test]
async fn a_connection_of_its_own_keeps_the_setting() {
    for clients in 2..=6 {
        let own: Vec<_> = (0..clients).map(|_| server(1, false)).collect();
        assert!(spread(&own, clients).await, "{clients} clients");
    }
}

#[tokio::test]
async fn a_connection_two_clients_share_does_not_keep_the_setting() {
    assert!(!spread(&[server(3, false)], 2).await);
}

#[tokio::test]
async fn connections_handed_out_in_turn_do_not_keep_the_setting() {
    for connections in 1..=6 {
        for clients in 2..=6 {
            assert!(
                !spread(&[server(connections, true)], clients).await,
                "{connections} connections, {clients} clients"
            );
        }
    }
}

/// Clients that land on several processes of one pooler meet as soon as there
/// is one more client than processes.
#[tokio::test]
async fn a_pooler_of_several_processes_does_not_keep_the_setting() {
    let clients = usize::try_from(CLIENTS).expect("a small number");
    for processes in 1..clients {
        let servers: Vec<_> = (0..processes).map(|_| server(2, false)).collect();
        assert!(!spread(&servers, clients).await, "{processes} processes");
    }
}

/// A plain server is passed for every key, with the smallest pool too.
#[tokio::test]
async fn a_direct_connection_passes_with_the_smallest_pool() {
    let db = testkit::empty_db().await.expect("testkit database");
    for size in [1, 2, 10] {
        let settings = DbConfig {
            max_connections: Some(size),
            ..DbConfig::new(db.url())
        };
        verify(&settings, serving(&settings))
            .await
            .expect("a direct connection keeps its settings");
    }
}

/// An address that takes a connection and says nothing ends the check with the
/// key, after the configured limit.
#[tokio::test]
async fn an_address_that_does_not_answer_is_refused_with_its_key() {
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a port");
    let port = silent.local_addr().expect("its address").port();
    let settings = DbConfig {
        acquire_timeout: ferrohealth_config::units::Duration::from_secs(0),
        ..DbConfig::new(format!("postgres://u:p@127.0.0.1:{port}/d"))
    };
    let refused = verify(&settings, serving(&settings))
        .await
        .expect_err("nobody answers");
    assert!(
        matches!(&refused, DbError::Session(SessionError::Unanswered { key, .. })
            if key == "[database] url"),
        "{refused}"
    );
}

#[test]
fn each_address_carries_the_key_it_is_configured_under() {
    let mut settings = DbConfig::new("postgres://shared/d");
    settings.party.url = Some(SecretUrl::new("postgres://party/d"));
    settings.party.migrate_url = Some(SecretUrl::new("postgres://party-migrator/d"));
    settings.migrate_url = Some(SecretUrl::new("postgres://migrator/d"));
    let keys: Vec<String> = serving(&settings).map(|address| address.key).collect();
    assert_eq!(
        keys,
        ["[database] url", "[database.party] url", "[database] url"]
    );

    let group = |dsn: &str, credential, domain| PreparationGroup {
        dsn: dsn.to_owned(),
        credential,
        domains: vec![domain],
    };
    let plan = [
        group(
            "postgres://migrator/d",
            PreparationCredential::Migrator,
            Domain::Clinical,
        ),
        group(
            "postgres://party-migrator/d",
            PreparationCredential::DomainMigrator,
            Domain::Party,
        ),
        group(
            "postgres://party/d",
            PreparationCredential::Runtime,
            Domain::Party,
        ),
    ];
    let keys: Vec<Address<'_>> = preparing(&settings, &plan).collect();
    let keys: Vec<&str> = keys.iter().map(|address| address.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "[database] migrate_url",
            "[database.party] migrate_url",
            "[database.party] url"
        ]
    );
}

#[test]
fn the_refusal_names_the_key_and_what_to_do() {
    let refused = SessionError::NotKept {
        key: "[database] migrate_url".to_owned(),
    }
    .to_string();
    for named in [
        "`[database] migrate_url`",
        "`pool_mode = session`",
        "installation/several-instances.html",
    ] {
        assert!(refused.contains(named), "{refused}");
    }
}

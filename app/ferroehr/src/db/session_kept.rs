// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The start check that a connection keeps what its session sets.
//!
//! Every pooled connection sets its domain's `search_path` and its statement
//! timeout once, when it opens ([`super::session`]), so each server connection
//! has to belong to one client for the whole session. PostgreSQL itself, a
//! proxy that keeps sessions and a pooler in session mode do that. No openEHR
//! spec governs this: our own design.

use sqlx::{Connection as _, PgConnection, Row as _};

use super::DbError;
use super::domain::{Domain, DomainPools};

/// How often each of the two sessions reads its own setting) back.
const LOOKS: usize = 4;

/// A client's session, which sets a mark and reads the mark in force.
trait Session {
    /// Sets `mark` for the rest of the session.
    async fn mark(&mut self, mark: &str) -> Result<(), sqlx::Error>;
    /// The mark the next statement of the session runs under.
    async fn marked(&mut self) -> Result<Option<String>, sqlx::Error>;
}

// NOTE: PostgreSQL docs, "Message Flow", "Simple Query": one exchange a statement, so the check
// needs no prepared statement kept beside the setting it asks about.
impl Session for PgConnection {
    async fn mark(&mut self, mark: &str) -> Result<(), sqlx::Error> {
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "SELECT set_config('ferroehr.session', '{mark}', false)"
        )))
        .execute(self)
        .await?;
        Ok(())
    }

    async fn marked(&mut self) -> Result<Option<String>, sqlx::Error> {
        sqlx::raw_sql("SELECT current_setting('ferroehr.session', true)")
            .fetch_one(self)
            .await?
            .try_get(0)
    }
}

/// Whether two sessions, each with a mark of its own, both read their own back
/// every time.
///
/// A session that keeps its settings always does. Where statements of two
/// clients share server connections, the two marks meet on one connection or a
/// look lands on a connection without the mark.
async fn kept(one: &mut impl Session, other: &mut impl Session) -> Result<bool, sqlx::Error> {
    let marks = [uuid::Uuid::now_v7(), uuid::Uuid::now_v7()].map(|m| m.simple().to_string());
    let [first, second] = &marks;
    one.mark(first).await?;
    other.mark(second).await?;
    for _ in 0..LOOKS {
        // Each reads twice in a row, so connections handed out in turn show too.
        for _ in 0..2 {
            if one.marked().await?.as_ref() != Some(first) {
                return Ok(false);
            }
        }
        for _ in 0..2 {
            if other.marked().await?.as_ref() != Some(second) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Refuses the first domain whose connections do not keep their session
/// settings, over two connections of its own for each domain.
///
/// # Errors
///
/// [`DbError::SessionNotKept`] naming the domain, and [`DbError::Sqlx`] when a
/// connection or a statement fails.
pub(super) async fn verify(pools: &DomainPools) -> Result<(), DbError> {
    for domain in Domain::ALL {
        let options = pools.get(domain).connect_options();
        let mut one = PgConnection::connect_with(&options).await?;
        let mut other = PgConnection::connect_with(&options).await?;
        let kept = kept(&mut one, &mut other).await?;
        one.close().await?;
        other.close().await?;
        if !kept {
            return Err(DbError::SessionNotKept { domain });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{Session, kept};
    use crate::db::DbError;
    use crate::db::domain::Domain;

    /// The server connections two clients share, each with the mark set on it,
    /// and the one the next statement runs on.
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

    #[tokio::test]
    async fn a_connection_of_its_own_keeps_the_setting() {
        let (one, other) = (server(1, false), server(1, false));
        assert!(
            kept(&mut Client(&one), &mut Client(&other))
                .await
                .expect("the stub answers")
        );
    }

    #[tokio::test]
    async fn a_connection_two_clients_share_does_not_keep_the_setting() {
        let shared = server(3, false);
        assert!(
            !kept(&mut Client(&shared), &mut Client(&shared))
                .await
                .expect("the stub answers")
        );
    }

    #[tokio::test]
    async fn connections_handed_out_in_turn_do_not_keep_the_setting() {
        for connections in 1..=6 {
            let shared = server(connections, true);
            assert!(
                !kept(&mut Client(&shared), &mut Client(&shared))
                    .await
                    .expect("the stub answers"),
                "{connections} connections"
            );
        }
    }

    #[test]
    fn the_refusal_names_the_domain_and_the_page_to_read() {
        let refused = DbError::SessionNotKept {
            domain: Domain::Party,
        }
        .to_string();
        assert!(refused.starts_with("the party database"), "{refused}");
        assert!(
            refused.contains("installation/several-instances.html"),
            "{refused}"
        );
    }
}

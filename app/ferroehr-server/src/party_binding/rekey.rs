// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `ferroehr party-binding rekey`: another binding key for a `PERSON`.
//!
//! A key can be a person's number, so the change is read from a file or standard
//! input and no message quotes it. No openEHR spec governs the binding: our own
//! design.

use std::path::Path;

use ferroehr::ids::VoId;
use ferroehr::service::demographic::rekey::{BindingKey, RekeyRequest};
use ferroehr::service::operator::Act;
use ferroehr::system_log::access_context::with_roles;
use ferroehr::system_log::event::{EventActionCode, ObjectClass};

use crate::operator::Operator;

/// Runs `ferroehr party-binding rekey` with the change `text` holds, in the
/// administrator role, which alone writes a party a login binds.
///
/// # Errors
/// A change that does not read, no live `PERSON`, one the mapping does not
/// bind, a key that is bound already, or a failure of the store.
#[expect(
    clippy::print_stderr,
    reason = "the subcommand says what it did (.claude/rules/reliability.md §tools)"
)]
pub(super) async fn run(
    text: &str,
    operator: &Operator,
    file: Option<&Path>,
    sets: &[(String, String)],
) -> anyhow::Result<()> {
    let (party_id, key) = change(text)?;
    let act = Act {
        operation: "admin_rekey_party",
        action: EventActionCode::Update,
        object: ObjectClass::ApplicationActivity,
        object_id: None,
    };
    crate::operator::run(operator, file, sets, async |session, config| {
        let roles = vec![config.authz.rbac.admin_role.clone()];
        let work = session.service.rekey_party(VoId(party_id), key);
        Ok(session.act(act, with_roles(roles, work)).await?)
    })
    .await?;
    eprintln!("the PERSON {party_id} carries the new binding key");
    Ok(())
}

/// The `PERSON` and the new key `text` names. A key can be a person's number,
/// so a refusal says where the text stops reading and quotes none of it.
///
/// # Errors
/// `text` is no change of a binding key.
fn change(text: &str) -> anyhow::Result<(uuid::Uuid, BindingKey)> {
    let RekeyRequest {
        party_id,
        issuer,
        id,
    } = serde_json::from_str(text).map_err(|refused| {
        anyhow::anyhow!(
            "the change does not read at line {} column {}: it is a JSON object of the texts \
             party_id, issuer and id",
            refused.line(),
            refused.column()
        )
    })?;
    Ok((party_id, BindingKey { issuer, value: id }))
}

#[cfg(test)]
mod tests {
    use super::change;

    const PARTY: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";

    #[test]
    fn a_change_names_a_person_and_a_key() {
        let text = format!(
            "{{\"party_id\":\"{PARTY}\",\"issuer\":\"https://login.example\",\"id\":\"940001234\"}}"
        );
        let (party, key) = change(&text).expect("a change");
        assert_eq!(party.to_string(), PARTY);
        assert_eq!(key.value, "940001234");
    }

    /// A key typed as a number, or under a wrong name, refuses the change
    /// without quoting it: it can be a person's number.
    #[test]
    fn a_change_that_does_not_read_is_refused_without_quoting_it() {
        for text in [
            format!("{{\"party_id\":\"{PARTY}\",\"issuer\":\"x\",\"id\":940001234}}"),
            format!("{{\"party_id\":\"{PARTY}\",\"issuer\":\"x\",\"940001234\":\"id\"}}"),
            "{\"party_id\":\"940001234\"}".to_owned(),
        ] {
            let refused = format!("{:?}", change(&text).expect_err("refused"));
            assert!(!refused.contains("940001234"), "{refused}");
        }
    }
}

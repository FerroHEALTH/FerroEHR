// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The note a party's version leaves for the journal of withdrawals, written by
//! the statement that writes the version. No openEHR spec governs a restore:
//! our own design (#8361).

use sqlx::PgConnection;
use uuid::Uuid;

use crate::ids::{EhrId, VoId};
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::policy_mark::TERMINOLOGY;
use crate::party_binding::store::parsed;
use crate::storage::error::StorageError;
use crate::storage::render::index::Rendered;
use crate::storage::sql_text::{SqlText, Token};
use crate::storage::version_repo::gate::Prior;
use crate::versioning::Kind;

/// Whether a version may end an access: every later version of a party or a
/// relationship, unless its writer showed that it `keeps_access`
/// ([`keeps_access`]). A first version withdraws nothing.
pub(crate) const fn withdraws(ehr_id: Option<EhrId>, sys_version: i32, keeps_access: bool) -> bool {
    ehr_id.is_none() && sys_version > 1 && !keeps_access
}

/// Whether a new version of `kind` in `lifecycle_state`, whose body holds `facts`,
/// leaves who may do what as the versions before it, `prior`, left it.
///
/// [`Facts`] is all of a party a binding or a grant is derived from, so two equal
/// ones say the same of every login, client, provider and role, whatever kind of
/// access is added to it later. A `ROLE`, a `GROUP` and a `PARTY_RELATIONSHIP` are
/// access as a whole and are not compared.
pub(crate) fn keeps_access(
    mapping: &BindingMapping,
    (kind, lifecycle_state): (Kind, &str),
    facts: Option<&Facts>,
    (rendered, prior): (Option<&Rendered>, &Prior),
) -> bool {
    if !matches!(kind, Kind::Person | Kind::Agent | Kind::Organisation) || !prior.previous_held {
        return false;
    }
    let (Some(facts), Some((_, before, body))) = (facts, &prior.last_body) else {
        return false;
    };
    if before != lifecycle_state {
        return false;
    }
    if kind != Kind::Organisation && rendered.is_some_and(|after| only_named_anew(body, after)) {
        return true;
    }
    // NOTE: our own design, a body that does not read shows nothing, so its version is noted.
    parsed(kind, body, mapping).is_ok_and(|held| held == *facts)
}

/// Whether `after` differs from the stored text `before` in its root `uid` and an
/// uncoded root `name` alone, on which no access hangs.
///
/// Both are compact canonical texts, so their members are compared in place and nothing
/// is allocated: the commonest change of a party costs its commit no second reading.
/// What it cannot tell is `false`, and the body is read.
fn only_named_anew(before: &str, after: &Rendered) -> bool {
    let mut left = before;
    for (index, member) in after.members(after.root()).iter().enumerate() {
        let (name, value) = (after.key(member), after.raw_text(Rendered::value(member)));
        let held = left
            .strip_prefix(if index == 0 { '{' } else { ',' })
            .and_then(|left| {
                left.strip_prefix('"')?
                    .strip_prefix(name)?
                    .strip_prefix("\":")
            });
        let Some(held) = held else {
            return false;
        };
        let rest = held.strip_prefix(value).or_else(|| {
            let (old, rest) = held.split_once('}')?;
            let flat = |object: &str| {
                object.starts_with('{')
                    && !object.trim_start_matches('{').contains(['{', '[', '\\'])
                    && !object.contains(TERMINOLOGY)
            };
            (matches!(name, "uid" | "name") && flat(old) && flat(value)).then_some(rest)
        });
        let Some(rest) = rest else {
            return false;
        };
        left = rest;
    }
    left == "}"
}

/// Writes to `sql` the CTE that notes the party `object`, once the CTE `v` wrote its
/// version, where a journal is kept.
pub(in crate::storage) fn cte(sql: &mut SqlText, object: Token) {
    sql.push(", wn AS ( INSERT INTO withdrawal_note (object_id) SELECT ")
        .token(object)
        .push(" FROM v WHERE (SELECT h.kept FROM withdrawal_head h) )");
}

/// Notes those of `versions` that may end an access, in one statement: for an
/// import, which writes its versions on its own and compares none of them. Each is
/// an object, its EHR, and the ordinal of the version.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(in crate::storage) async fn note(
    tx: &mut PgConnection,
    versions: impl Iterator<Item = (VoId, Option<EhrId>, i32)>,
) -> Result<(), StorageError> {
    let objects: Vec<Uuid> = versions
        .filter(|(_, ehr_id, sys_version)| withdraws(*ehr_id, *sys_version, false))
        .map(|(object, ..)| object.0)
        .collect();
    if objects.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO withdrawal_note (object_id) SELECT n.id FROM unnest($1::uuid[]) AS n (id) \
          WHERE (SELECT h.kept FROM withdrawal_head h)",
    )
    .bind(objects)
    .execute(tx)
    .await?;
    Ok(())
}

/// Notes `party`, which a load brought back, when a line says that something was
/// withdrawn on it: the newest one would erase it once more after a restore.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(crate) async fn loaded(tx: &mut PgConnection, party: VoId) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO withdrawal_note (object_id) SELECT w.object_id FROM withdrawal w \
          WHERE w.object_id = $1 AND (SELECT h.kept FROM withdrawal_head h)",
    )
    .bind(party)
    .execute(tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::value::RawValue;

    use super::*;

    const ONE: &str = r#"{"name":{"value":"one"},"roles":[],"uid":{"value":"a::1"}}"#;

    fn unchanged(before: &str, after: &str) -> bool {
        let after: &RawValue = serde_json::from_str(after).expect("JSON");
        let after: std::collections::BTreeMap<&str, &RawValue> =
            serde_json::from_str(after.get()).expect("an object");
        let after = crate::storage::render::index::render(&after).expect("rendered");
        only_named_anew(before, &after)
    }

    #[test]
    fn only_a_plain_name_and_the_uid_pass_unread() {
        assert!(unchanged(
            ONE,
            r#"{"name":{"value":"two"},"roles":[],"uid":{"value":"a::2"}}"#
        ));
        for changed in [
            r#"{"name":{"value":"two"},"roles":[1],"uid":{"value":"a::2"}}"#,
            r#"{"name":{"value":"openehr_access"},"roles":[],"uid":{"value":"a::2"}}"#,
            r#"{"name":{"value":"one"},"uid":{"value":"a::2"}}"#,
            r#"{"name":{"value":"t","mappings":[{}]},"roles":[],"uid":{"value":"a::2"}}"#,
            r#"{"name":{"value":"one"},"other":{},"roles":[],"uid":{"value":"a::2"}}"#,
        ] {
            assert!(!unchanged(ONE, changed), "{changed}");
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The access policy pages' props: the registers, the roles and system
//! agents that hold grants, and one role with its grants, its performer and
//! its versions.
//!
//! The parties these pages name are the CDR's policy parties and the
//! performers of their roles, named by the ids the CDR minted. No
//! specification governs the pages: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use openehr_rm::v1_2::common::generic::revision_history::RevisionHistory;
use openehr_rm::v1_2::common::generic::revision_history_item::RevisionHistoryItem;
use serde::Serialize;

use crate::cdr::grants::{Grant, Qualifier, RoleGrant, Standing, SystemAgent, Validity};
use crate::cdr::parties::PartyKind;
use crate::cdr::registers::{Held, Register};
use crate::views::composition::Commit;
use crate::views::part::Part;

/// One register of the page, with what it holds or how its read failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRow {
    /// Which register.
    pub register: Register,
    /// What it holds.
    pub held: Part<Held>,
}

/// One grant of a role, as its pages draw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantView {
    /// The operation's code.
    pub operation: String,
    /// The operation's rubric, as the role wrote it.
    pub rubric: String,
    /// What qualifies it.
    pub qualifiers: Vec<Qualifier>,
    /// The capability's validity.
    pub validity: Validity,
    /// Whether it holds now, or when it does.
    pub standing: Standing,
}

impl GrantView {
    /// The grant `grant`, judged at `now`.
    fn of(grant: &Grant, now: jiff::Timestamp) -> Self {
        Self {
            operation: grant.operation.code.clone(),
            rubric: grant.operation.rubric.clone(),
            qualifiers: grant.qualifiers.clone(),
            validity: grant.validity.clone(),
            standing: grant.standing(now),
        }
    }
}

/// The party a role is performed by, named when the CDR shows it.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformerView {
    /// Its versioned-object id.
    pub id: String,
    /// Its kind, when the role's reference names one.
    pub kind: Option<PartyKind>,
    /// Its name, `None` when the CDR does not show it.
    pub name: Option<String>,
}

impl fmt::Debug for PerformerView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PerformerView")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// A qualifier of a role's grants, and the one operation it limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Condition {
    /// The operation's code; `None` when it limits every grant of the role.
    pub operation: Option<String>,
    /// The qualifier.
    #[serde(flatten)]
    pub qualifier: Qualifier,
}

/// What qualifies `grants`, each once, in order: a qualifier only some of
/// them have names the operation it limits, so no other looks limited by it.
fn conditions(grants: &[Grant]) -> Vec<Condition> {
    let mut found: Vec<Condition> = Vec::new();
    for grant in grants {
        for qualifier in &grant.qualifiers {
            let shared = grants
                .iter()
                .all(|other| other.qualifiers.contains(qualifier));
            let condition = Condition {
                operation: (!shared).then(|| grant.operation.code.clone()),
                qualifier: qualifier.clone(),
            };
            if !found.contains(&condition) {
                found.push(condition);
            }
        }
    }
    found
}

/// One role of the list.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleRow {
    /// The role's versioned-object id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Who performs it.
    pub performer: PerformerView,
    /// The operation codes it grants, each once, in order.
    pub operations: Vec<String>,
    /// What qualifies them, each once, in order.
    pub qualifiers: Vec<Condition>,
    /// The role's validity.
    pub validity: Validity,
    /// Whether it holds a grant now.
    pub standing: Standing,
}

impl fmt::Debug for RoleRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The performer of `role`, named from `names`.
fn performer_of(role: &RoleGrant, names: &BTreeMap<String, String>) -> PerformerView {
    PerformerView {
        id: role.performer.id.clone(),
        kind: role.performer.kind,
        name: names.get(&role.performer.id).cloned(),
    }
}

impl RoleRow {
    /// The role `role`, its performer named from `names`, judged at `now`.
    #[must_use]
    pub fn of(role: &RoleGrant, names: &BTreeMap<String, String>, now: jiff::Timestamp) -> Self {
        let mut seen = BTreeSet::new();
        let operations = role
            .grants
            .iter()
            .map(|grant| grant.operation.code.clone())
            .filter(|code| seen.insert(code.clone()))
            .collect();
        Self {
            id: role.id.clone(),
            name: role.name.clone(),
            performer: performer_of(role, names),
            operations,
            qualifiers: conditions(&role.grants),
            validity: role.validity.clone(),
            standing: role.standing(now),
        }
    }
}

/// One system agent of the list.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRow {
    /// The agent's versioned-object id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The OAuth 2.0 client id.
    pub client_id: String,
    /// The token issuer.
    pub issuer: String,
    /// The names of the providers it acts for; an id when the CDR does not
    /// show the provider's name.
    pub acts_for: Vec<String>,
}

impl fmt::Debug for AgentRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentRow")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl AgentRow {
    /// The agent `agent`, with the providers `links` names for it, named
    /// from `names`.
    #[must_use]
    pub fn of(
        agent: &SystemAgent,
        links: &BTreeMap<String, Vec<String>>,
        names: &BTreeMap<String, String>,
    ) -> Self {
        Self {
            id: agent.id.clone(),
            name: agent.name.clone(),
            client_id: agent.client_id.clone(),
            issuer: agent.issuer.clone(),
            acts_for: links
                .get(&agent.id)
                .into_iter()
                .flatten()
                .map(|id| names.get(id).cloned().unwrap_or_else(|| id.clone()))
                .collect(),
        }
    }
}

/// A list of the page and whether the CDR held more than it read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing<T> {
    /// The rows.
    pub rows: Vec<T>,
    /// Whether the list reached the most one read takes.
    pub capped: bool,
}

/// One role with its grants, who performs it and its versions.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleDetail {
    /// The role's versioned-object id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Its grants, one per operation of each capability.
    pub grants: Vec<GrantView>,
    /// Who performs it.
    pub performer: PerformerView,
    /// The role's validity.
    pub validity: Validity,
    /// Whether it holds a grant now.
    pub standing: Standing,
    /// Its versions.
    pub history: Part<History>,
}

impl fmt::Debug for RoleDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RoleDetail")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl RoleDetail {
    /// The role `role`, its performer named from `names`, judged at `now`,
    /// with the versions `history` read.
    #[must_use]
    pub fn of(
        role: &RoleGrant,
        names: &BTreeMap<String, String>,
        history: Part<History>,
        now: jiff::Timestamp,
    ) -> Self {
        Self {
            id: role.id.clone(),
            name: role.name.clone(),
            grants: role
                .grants
                .iter()
                .map(|grant| GrantView::of(grant, now))
                .collect(),
            performer: performer_of(role, names),
            validity: role.validity.clone(),
            standing: role.standing(now),
            history,
        }
    }
}

/// A versioned party's versions: how many, and its first and latest commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    /// How many versions.
    pub versions: usize,
    /// The first version's commit.
    pub created: Commit,
    /// The latest version's commit.
    pub changed: Commit,
}

impl From<&RevisionHistory> for History {
    fn from(history: &RevisionHistory) -> Self {
        let first = history.items.head();
        let last = history.items.last().unwrap_or(first);
        let audit = |item: &RevisionHistoryItem| Commit::from(item.audits.head());
        Self {
            versions: history.items.len(),
            created: audit(first),
            changed: audit(last),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::cdr::grants::Code;

    use super::*;

    fn grant(operation: &str, scopes: &[&str]) -> Grant {
        Grant {
            operation: Code {
                code: operation.to_owned(),
                rubric: operation.to_owned(),
            },
            qualifiers: scopes
                .iter()
                .map(|scope| Qualifier {
                    code: String::from("scope"),
                    text: (*scope).to_owned(),
                })
                .collect(),
            validity: Validity::default(),
        }
    }

    #[test]
    fn a_condition_names_the_operation_it_limits_unless_it_limits_every_grant() {
        let found = conditions(&[
            grant("read", &["ward4", "night"]),
            grant("write", &["ward4"]),
        ]);
        let written: Vec<(Option<&str>, &str)> = found
            .iter()
            .map(|condition| {
                (
                    condition.operation.as_deref(),
                    condition.qualifier.text.as_str(),
                )
            })
            .collect();
        assert_eq!(written, [(None, "ward4"), (Some("read"), "night")]);
    }
}

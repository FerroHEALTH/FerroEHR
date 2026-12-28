// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The roles of a SCIM User: each value of its `roles` (RFC 7643 §4.1.2) is
//! one `ROLE` its `PERSON` performs, named by the role.
//!
//! A `ROLE`'s type is its name (RM demographic
//! `org.openehr.rm.demographic.party.adoc`, `PARTY.type()` with the invariant
//! `type = name`), so a role value is the `DV_CODED_TEXT` `name` of a `ROLE`
//! of the professional role template, coded in the terminology the client's
//! `scim_provision` grant names, whose `performer` is the User's `PERSON`
//! and whose `time_validity` starts at the add. A removal ends it: the next
//! version holds the date of the removal as its exclusive upper bound, so
//! the role holds through the day before and the history stays, and the
//! `PERSON`'s `roles` no longer lists it, as it plays the role no more (RM
//! demographic `org.openehr.rm.demographic.actor.adoc`, `ACTOR.roles`). Both
//! versions the User's `PERSON` gains move its entity tag. The access
//! evaluator reads a role from the caller facts each `ROLE` commit writes
//! (`party_binding::grants::caller`), so a change decides the next request.
//! RFC 7643 sets no vocabulary for `roles` and RFC 7644 §2 leaves the
//! authorization model out: the mapping is our own design (#5625).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the commit interior carries the canonical \
              fragment the seam produced once; stored-content serving"
)]

use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use serde_json::Value;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::demographic::mapped_write::party_ref;
use crate::service::demographic::party_set::NewParty;
use crate::service::demographic::support;
use crate::service::demographic::types::PartyKind;
use crate::versioning::Kind;
use crate::versioning::body::decoded;
use crate::versioning::change::{Change, WriteEnvelope};
use openehr_rm::draft::access_control::terminology::{TERMINOLOGY_ID_ACCESS, coded_text};

/// A role a User holds: the code of its `ROLE`'s name in its terminology.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UserRole {
    /// The terminology the name is coded in.
    pub terminology: String,
    /// The code.
    pub code: String,
}

/// What a SCIM client writes of a User's roles.
///
/// It holds the terminology the client's grant codes roles in, the codes the
/// request adds and the codes it ends. Every other
/// role of the User is left as it is, whatever changed since the request read it.
#[derive(Debug, Clone)]
pub struct RoleWrite {
    /// The template of the `ROLE`s, the professional role template.
    pub role_template: String,
    /// The `PARTY_REF.namespace` the `PERSON` and the `ROLE`s name each
    /// other in.
    pub namespace: String,
    /// The terminology the roles are coded in.
    pub terminology: String,
    /// The codes the User gains.
    pub add: Vec<String>,
    /// The codes the User loses.
    pub end: Vec<String>,
}

/// The changes a [`RoleWrite`] makes beside the User's `PERSON`.
#[derive(Default)]
pub(super) struct RoleChanges {
    /// The end of each `ROLE` the User loses.
    pub(super) ended: Vec<Change>,
    /// The creation of each `ROLE` the User gains.
    pub(super) given: Vec<Change>,
}

/// One role `ROLE` of a User in force: its container, and the tree, the state
/// and the body of its head.
pub(super) struct Held {
    pub(super) vo_id: VoId,
    tree: crate::versioning::object_version_id::TreeId,
    lifecycle_state: String,
    body: Value,
}

impl FerroEhrService {
    /// The roles the `PERSON` `body` holds today: the coded names of the
    /// `ROLE`s of the professional role template it lists in `roles`, in force
    /// and not deleted, in code order.
    ///
    /// # Errors
    /// A storage failure.
    pub async fn user_roles(&self, body: &Value) -> Result<Vec<UserRole>, ServiceError> {
        let today = crate::party_binding::source::today();
        let mut roles: Vec<UserRole> = self
            .role_parties(body, &today)
            .await?
            .into_iter()
            .filter_map(|held| role_of(&held.body))
            .collect();
        roles.sort();
        roles.dedup();
        Ok(roles)
    }

    /// The changes `write` makes to the roles of the User `person` in its
    /// terminology: a new `ROLE` for each role it gains, listed in the `roles` of
    /// `body`, and the end of each `ROLE` naming a role it loses, listed there no
    /// more. A write that is `ending` the User's access gives nothing, and leaves a
    /// policy `ROLE` to the administrator. `body` is that of the version the commit follows, and
    /// both belong to its CONTRIBUTION. Roles of another terminology are left as
    /// they are.
    ///
    /// # Errors
    /// The refusals of a new `ROLE` by its template and a storage failure.
    pub(super) async fn role_changes(
        &self,
        person: VoId,
        body: &mut Value,
        write: &RoleWrite,
        ending: bool,
    ) -> Result<RoleChanges, ServiceError> {
        let today = crate::party_binding::source::today();
        let held: Vec<(String, Held)> = self
            .role_parties(body, &today)
            .await?
            .into_iter()
            .filter_map(|held| {
                role_of(&held.body)
                    .filter(|role| role.terminology == write.terminology)
                    .map(|role| (role.code, held))
            })
            .collect();
        let mut lost: Vec<&Held> = held
            .iter()
            .filter(|(code, _)| write.end.contains(code))
            .map(|(_, role)| role)
            .collect();
        if ending {
            let ids = lost.iter().map(|role| role.vo_id).collect();
            let ids = self.without_policy(person, ids).await?;
            lost.retain(|role| ids.contains(&role.vo_id));
        }
        let mut changes = RoleChanges::default();
        for role in lost {
            changes.ended.push(ended(role, &today)?);
            unlist(body, role.vo_id);
        }
        for code in write.add.iter().filter(|_| !ending) {
            if held.iter().any(|(held, _)| held == code) {
                continue;
            }
            let role = self.new_role(person, body, write, code).await?;
            let envelope = WriteEnvelope {
                lifecycle_state: role.lifecycle_state,
                ..WriteEnvelope::default()
            };
            let given = decoded(Kind::Role, role.body, false)?;
            changes.given.push(Change::create_allocated(
                role.id,
                Kind::Role,
                given,
                envelope,
            ));
        }
        Ok(changes)
    }

    /// The new `ROLE` that gives the `PERSON` `person` the role `code` of `write`
    /// from today, listed in the `roles` of `body`, the version of the `PERSON`
    /// the same CONTRIBUTION commits.
    ///
    /// # Errors
    /// The refusals of a new `ROLE` by its template and a storage failure.
    pub(super) async fn new_role(
        &self,
        person: VoId,
        body: &mut Value,
        write: &RoleWrite,
        code: &str,
    ) -> Result<NewParty, ServiceError> {
        let id = self.allocate_party_id();
        let mut role = self
            .professional_role_body(&write.role_template, person, &write.namespace)
            .await?;
        if let Some(object) = role.as_object_mut() {
            object.insert("name".to_owned(), coded(&write.terminology, code));
            let today = crate::party_binding::source::today();
            object.insert("time_validity".to_owned(), from(&today));
        }
        if let Some(roles) = body
            .as_object_mut()
            .map(|object| {
                object
                    .entry("roles")
                    .or_insert_with(|| Value::Array(Vec::new()))
            })
            .and_then(Value::as_array_mut)
        {
            roles.push(party_ref(&write.namespace, "ROLE", id.id()));
        }
        Ok(NewParty {
            id,
            kind: PartyKind::Role,
            lifecycle_state: Some(self.first_state(&role, &write.role_template).await?),
            body: role,
        })
    }

    /// The `ROLE`s of the professional role template the `PERSON` `body`
    /// lists in `roles`, in force on `today` and not deleted.
    async fn role_parties(&self, body: &Value, today: &str) -> Result<Vec<Held>, ServiceError> {
        Ok(self
            .professional_role_parties(body)
            .await?
            .into_iter()
            .filter(|held| in_force(held.body.get("time_validity"), today))
            .collect())
    }

    /// The live `ROLE`s of the professional role template the `PERSON`
    /// `body` lists in `roles`, whatever their validity.
    pub(super) async fn professional_role_parties(
        &self,
        body: &Value,
    ) -> Result<Vec<Held>, ServiceError> {
        let listed = body
            .get("roles")
            .and_then(Value::as_array)
            .map_or_default(Vec::as_slice);
        let mut held = Vec::new();
        for reference in listed {
            // NOTE: a reference whose root is no UUID names no container of this store.
            let Some(role) = reference
                .pointer("/id/value")
                .and_then(Value::as_str)
                .and_then(|value| VoId::from_uid_head(value).ok())
            else {
                continue;
            };
            if self.party_current(PartyKind::Role, role).await?.is_none() {
                continue;
            }
            let version = self
                .load_party_version(PartyKind::Role, role, None, None)
                .await?;
            if version.deleted() {
                continue;
            }
            let (tree, lifecycle_state) = (version.tree, version.lifecycle_state.clone());
            let read = support::live_response(role, version)?;
            let professional = read
                .body
                .pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str)
                .is_some_and(|template| self.binding.is_professional_role(template));
            if professional {
                held.push(Held {
                    vo_id: role,
                    tree,
                    lifecycle_state,
                    body: read.body,
                });
            }
        }
        Ok(held)
    }
}

/// The end of the `ROLE` `role` before `today`: its next version, in the state its
/// head is in and with nothing but its `time_validity` changed, so no fault it was
/// stored with keeps the role in force. A `ROLE` in a state that takes no update
/// (RM common `master06-change_control_package.adoc` §Version Lifecycle) is
/// deleted.
///
/// # Errors
/// None of a stored body: it is committed as the value it is.
fn ended(role: &Held, today: &str) -> Result<Change, ServiceError> {
    use crate::versioning::lifecycle::state;
    if !matches!(
        role.lifecycle_state.as_str(),
        state::COMPLETE | state::INCOMPLETE
    ) {
        return Ok(Change::delete(role.vo_id, Kind::Role, Some(role.tree)));
    }
    let mut body = role.body.clone();
    let lower = body
        .pointer("/time_validity/lower/value")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(object) = body.as_object_mut() {
        object.insert("time_validity".to_owned(), until(lower.as_deref(), today));
    }
    let envelope = WriteEnvelope {
        lifecycle_state: Some(role.lifecycle_state.clone()),
        ..WriteEnvelope::default()
    };
    Ok(Change::modify(
        role.vo_id,
        Kind::Role,
        decoded(Kind::Role, body, true)?,
        Some(role.tree),
        None,
        envelope,
    ))
}

/// Takes the `ROLE` `role` off the `roles` of the `PERSON` `body`, and the
/// attribute with the last of them.
fn unlist(body: &mut Value, role: VoId) {
    let Some(object) = body.as_object_mut() else {
        return;
    };
    let Some(roles) = object.get_mut("roles").and_then(Value::as_array_mut) else {
        return;
    };
    roles.retain(|reference| {
        reference
            .pointer("/id/value")
            .and_then(Value::as_str)
            .and_then(|value| VoId::from_uid_head(value).ok())
            != Some(role)
    });
    if roles.is_empty() {
        object.remove("roles");
    }
}

/// The role a `ROLE` `body` names: its `name` when that is a `DV_CODED_TEXT`
/// of a terminology other than the operation terminology.
fn role_of(body: &Value) -> Option<UserRole> {
    let name = body.get("name")?;
    if name.get("_type").and_then(Value::as_str) != Some("DV_CODED_TEXT") {
        return None;
    }
    let terminology = name
        .pointer("/defining_code/terminology_id/value")
        .and_then(Value::as_str)?;
    let code = name
        .pointer("/defining_code/code_string")
        .and_then(Value::as_str)?;
    (terminology != TERMINOLOGY_ID_ACCESS).then(|| UserRole {
        terminology: terminology.to_owned(),
        code: code.to_owned(),
    })
}

/// Whether the `DV_INTERVAL<DV_DATE>` `validity` holds the ISO 8601 date
/// `today`; an absent interval holds every date.
fn in_force(validity: Option<&Value>, today: &str) -> bool {
    let Some(validity) = validity else {
        return true;
    };
    let bound = |side: &str| {
        validity
            .pointer(&format!("/{side}/value"))
            .and_then(Value::as_str)
    };
    let included = |side: &str| {
        validity
            .get(format!("{side}_included"))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    let above = bound("lower").is_none_or(|lower| {
        if included("lower") {
            lower <= today
        } else {
            lower < today
        }
    });
    let below = bound("upper").is_none_or(|upper| {
        if included("upper") {
            today <= upper
        } else {
            today < upper
        }
    });
    above && below
}

/// The `DV_CODED_TEXT` of `code` in `terminology`, its value the code.
fn coded(terminology: &str, code: &str) -> Value {
    openehr_its::json::to_canonical_value(&coded_text(terminology, code, code))
}

/// The `DV_DATE` of the ISO 8601 date `value`.
fn date(value: &str) -> DvDate {
    DvDate {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        value: value.to_owned(),
    }
}

/// The validity of a role added on `today`: from that date, with no end.
fn from(today: &str) -> Value {
    openehr_its::json::to_canonical_value(&DvInterval {
        lower: Some(date(today)),
        upper: None,
        lower_unbounded: false,
        upper_unbounded: true,
        lower_included: true,
        upper_included: false,
    })
}

/// The validity of a role from `lower` (unbounded when `None`) ended before
/// `today`.
fn until(lower: Option<&str>, today: &str) -> Value {
    openehr_its::json::to_canonical_value(&DvInterval {
        lower: lower.map(date),
        upper: Some(date(today)),
        lower_unbounded: lower.is_none(),
        upper_unbounded: false,
        lower_included: lower.is_some(),
        upper_included: false,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_role_holds_within_its_validity() {
        assert!(in_force(None, "2026-11-14"));
        assert!(in_force(Some(&from("2026-11-14")), "2026-11-14"));
        assert!(!in_force(Some(&from("2026-11-15")), "2026-11-14"));
        let ended = until(Some("2026-11-01"), "2026-11-14");
        assert!(in_force(Some(&ended), "2026-11-13"));
        assert!(!in_force(Some(&ended), "2026-11-14"));
        assert!(!in_force(
            Some(&until(Some("2026-11-14"), "2026-11-14")),
            "2026-11-14"
        ));
    }

    #[test]
    fn a_role_is_a_coded_name_outside_the_operation_terminology() {
        let named = |name: Value| json!({ "_type": "ROLE", "name": name });
        assert_eq!(
            role_of(&named(coded("urn:example:roles", "NURSE"))),
            Some(UserRole {
                terminology: "urn:example:roles".to_owned(),
                code: "NURSE".to_owned()
            })
        );
        assert_eq!(role_of(&named(coded(TERMINOLOGY_ID_ACCESS, "NURSE"))), None);
        assert_eq!(
            role_of(&named(json!({ "_type": "DV_TEXT", "value": "Nurse" }))),
            None
        );
    }
}

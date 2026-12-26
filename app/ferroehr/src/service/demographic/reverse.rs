// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `PARTY.reverse_relationships`, the references a target party carries.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): stored-content serving; the references join \
              the canonical party body the read serves"
)]

use indexmap::IndexMap;
use openehr_base::prelude::{HierObjectId, LocatableRef, UidBasedId};
use serde_json::Value;

use crate::access_log::member::PartyClass;
use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::ids::VoId;
use crate::service::FerroEhrService;
use crate::service::demographic::care_relationship::Revealed;
use crate::service::demographic::care_visible::{care_of_body, reveal};
use crate::service::demographic::types::PartyKind;
use crate::storage::party_reverse::ReverseRelationship;
use crate::versioning::Kind;
use crate::versioning::read::demographic_current;

/// One party's `reverse_relationships`: the references, and the source
/// parties whose current versions the read disclosed and the subjects of the
/// care relationships it listed, for the access record.
#[derive(Debug, Clone, Default)]
pub struct ReverseRelationships {
    /// One canonical `LOCATABLE_REF` per relationship, in index order.
    pub references: Vec<Value>,
    /// The distinct source parties, by container and class, in index order, of
    /// the relationships that are no care relationship.
    pub sources: Vec<(uuid::Uuid, PartyClass)>,
    /// Each subject the listed care relationships reveal, as a read of the
    /// care relationship resources records them.
    pub revealed: Revealed,
}

/// The container id of the party `row`'s relationship starts from: the
/// source party that holds an inline relationship, or the party a standalone
/// relationship's own `source` names (RM `PARTY_RELATIONSHIP.source`).
///
/// # Errors
/// The fault of a standalone relationship whose `source` names no party
/// container.
fn source_party(row: &ReverseRelationship) -> Result<uuid::Uuid, ServiceError> {
    if !row.standalone {
        return Ok(row.source_vo_id.0);
    }
    row.source_ref
        .as_deref()
        .and_then(crate::party_binding::derive::container)
        .ok_or_else(|| {
            ServiceError::exception(format!(
                "relationship {} names no source party container",
                row.source_vo_id
            ))
        })
}

/// The path of one inline relationship in its source party's data, which
/// names that one relationship and no sibling.
///
/// BASE `architecture_overview/master11-paths.adoc` §Data Paths and
/// Uniqueness: a `uid` predicate is "the preferred method to achieve runtime
/// unique node identification", a `name/value` predicate is unique where the
/// names are, and the positional predicate is unique where the order of a
/// container is preserved, which the stored body preserves. The path takes
/// the first of the three that names one relationship: the `uid` when no
/// sibling shares it, else the archetype node id and the name when no
/// sibling shares both, else the position. No specification fixes which path
/// a `reverse_relationships` reference carries: our own design.
fn relationship_path(row: &ReverseRelationship) -> String {
    let quotable = |text: &&str| !text.contains('\'');
    let uid = row.uid.as_deref().filter(quotable);
    let name = row.name.as_deref().filter(quotable);
    match (uid, name, row.node_id.as_deref()) {
        (Some(uid), _, Some(node)) if row.uid_unique => {
            format!("/relationships[{node} and uid='{uid}']")
        }
        (Some(uid), _, None) if row.uid_unique => format!("/relationships[uid='{uid}']"),
        (_, Some(name), Some(node)) if row.name_unique => {
            format!("/relationships[{node} and name/value='{name}']")
        }
        _ => format!("/relationships[{}]", row.position),
    }
}

impl FerroEhrService {
    /// The `reverse_relationships` of a party in the RM 1.1.0 model: one
    /// `LOCATABLE_REF` per `PARTY_RELATIONSHIP` whose target is the party's
    /// version container, as they stand now when `at` is `None`, else at `at`.
    ///
    /// RM 1.1.0 demographic §Party Relationships
    /// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/demographic.html#_party_relationships>):
    /// a party lists the relationships it is the target of in
    /// `reverse_relationships`, "by references". The reference names the source
    /// party's version container by `HIER_OBJECT_ID` and the relationship by its
    /// path in that party's data. A read of a past version passes its commit
    /// instant; no openEHR spec says how a derived list behaves on an old
    /// version, so that is our own design (#5473).
    ///
    /// # Errors
    /// - [`ServiceError`] on a storage/database fault during the read.
    pub async fn party_reverse_relationships(
        &self,
        vo_id: VoId,
        at: Option<jiff::Timestamp>,
    ) -> Result<ReverseRelationships, ServiceError> {
        // NOTE: RM 1.1.0 `PARTY_RELATIONSHIP.Target_valid` negates this list (#1576,
        // upstream-confirmed; Veredictum report 1053); the package text and
        // `PARTY.Reverse_relationships_validity` both require it, and they decide.
        let rows = {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            crate::storage::party_reverse::reverse_of(&mut conn, vo_id, at).await?
        };
        let (rows, revealed) = self.reverse_visible(rows).await?;
        let mut out = ReverseRelationships {
            revealed,
            ..ReverseRelationships::default()
        };
        let mut sources: IndexMap<uuid::Uuid, PartyClass> = IndexMap::new();
        for row in &rows {
            out.references
                .push(openehr_its::json::to_canonical_value(&LocatableRef {
                    namespace: "local".to_owned(),
                    r#type: "PARTY_RELATIONSHIP".to_owned(),
                    id: UidBasedId::HierObjectId(HierObjectId::from(row.source_vo_id.0)),
                    // A standalone container is the relationship itself, so
                    // the reference needs no path into it.
                    path: (!row.standalone).then(|| relationship_path(row)),
                }));
            let source = source_party(row)?;
            if row.care_text.is_none() {
                // NOTE: RM demographic §Party Relationships, a relationship may name a source this
                // repository does not hold, which is legitimately of no class it knows.
                let class = row.source_kind.as_deref().and_then(PartyClass::of_name);
                sources
                    .entry(source)
                    .or_insert(class.unwrap_or(PartyClass::Party));
            }
        }
        out.sources = sources.into_iter().collect();
        Ok(out)
    }

    /// Of `rows`, those the running request may list, with each subject the
    /// care relationships among them reveal: a care relationship of a subject
    /// whose record the caller may not read is left out, as the care
    /// relationship resources leave it out of a list, and one that names no
    /// subject or provider is left out too. Every other row is kept, with its
    /// `care_text` cleared.
    ///
    /// # Errors
    /// The fault of a stored relationship that does not parse; `503` when a
    /// store cannot be read.
    async fn reverse_visible(
        &self,
        rows: Vec<ReverseRelationship>,
    ) -> Result<(Vec<ReverseRelationship>, Revealed), ServiceError> {
        let mut cared = Vec::new();
        let mut kept = Vec::with_capacity(rows.len());
        for mut row in rows {
            let Some(text) = row.care_text.as_deref() else {
                kept.push((row, None));
                continue;
            };
            let data: Value = serde_json::from_str(text).map_err(|error| {
                ServiceError::exception(format!(
                    "a relationship of party {}: {error}",
                    row.source_vo_id
                ))
            })?;
            match care_of_body(row.source_vo_id, &data) {
                Ok(Some(listed)) => {
                    cared.push(listed.clone());
                    kept.push((row, Some(listed)));
                }
                Ok(None) => {
                    row.care_text = None;
                    kept.push((row, None));
                }
                Err(ServiceError::NotFound(_)) => {}
                Err(other) => return Err(other),
            }
        }
        if cared.is_empty() {
            return Ok((
                kept.into_iter().map(|(row, _)| row).collect(),
                Revealed::default(),
            ));
        }
        let (visible, records) = self.care_visible(cared).await?;
        let rows = kept
            .into_iter()
            .filter(|(_, listed)| {
                listed
                    .as_ref()
                    .is_none_or(|listed| visible.contains(listed))
            })
            .map(|(row, _)| row)
            .collect();
        Ok((rows, reveal(&visible, &records)))
    }

    /// The kind of the party whose version container is `vo_id`: what an
    /// address that names no kind, such as the `reverse_relationships()`
    /// extension route's, reads a party through.
    ///
    /// # Errors
    /// - [`ServiceError`] mapped from `404` — `vo_id` names no party (an
    ///   unknown id, a `PARTY_RELATIONSHIP` container, or a clinical object).
    /// - [`ServiceError`] on a storage/database fault during the read.
    pub async fn party_kind(&self, vo_id: VoId) -> Result<PartyKind, ServiceError> {
        let kind = demographic_current(&self.demographic_pool, vo_id)
            .await?
            .map(|current| current.kind);
        match kind {
            Some(Kind::Agent) => Ok(PartyKind::Agent),
            Some(Kind::Group) => Ok(PartyKind::Group),
            Some(Kind::Organisation) => Ok(PartyKind::Organisation),
            Some(Kind::Person) => Ok(PartyKind::Person),
            Some(Kind::Role) => Ok(PartyKind::Role),
            _ => Err(ServiceError::not_found(
                Missing::VersionedObject,
                format!("PARTY {vo_id}"),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(uid: Option<&str>, name: Option<&str>, unique: (bool, bool)) -> ReverseRelationship {
        ReverseRelationship {
            source_vo_id: VoId(uuid::Uuid::nil()),
            node_id: Some("at0001".to_owned()),
            name: name.map(str::to_owned),
            uid: uid.map(str::to_owned),
            position: 3,
            name_unique: unique.0,
            uid_unique: unique.1,
            standalone: false,
            source_ref: None,
            source_kind: None,
            care_text: None,
        }
    }

    /// The path takes a unique `uid`, else a unique name, else the position
    /// (BASE `master11-paths.adoc` §Data Paths and Uniqueness).
    #[test]
    fn the_path_takes_the_first_unique_predicate() {
        for (row, path) in [
            (
                row(Some("u-1"), Some("a"), (true, true)),
                "/relationships[at0001 and uid='u-1']",
            ),
            (
                row(Some("u-1"), Some("a"), (true, false)),
                "/relationships[at0001 and name/value='a']",
            ),
            (
                row(None, Some("a"), (true, false)),
                "/relationships[at0001 and name/value='a']",
            ),
            (row(None, Some("a"), (false, false)), "/relationships[3]"),
            (
                row(None, Some("o'clock"), (true, false)),
                "/relationships[3]",
            ),
            (row(Some("u'1"), None, (false, true)), "/relationships[3]"),
        ] {
            assert_eq!(relationship_path(&row), path, "{row:?}");
        }
    }
}

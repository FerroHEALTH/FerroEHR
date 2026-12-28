// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The relationships a party update stores as `PARTY_RELATIONSHIP`s of their
//! own (#7191).
//!
//! RM demographic `master02-demographic_package.adoc` §Party Relationships
//! places a relationship in the data of its source party (`PARTY.relationships`,
//! `PARTY_RELATIONSHIP.Source_valid`), and the draft access control package
//! (The Relationship Store) stores a coded relationship one by one. A party
//! update whose `relationships` hold a care relationship, a membership, a
//! representation or a kinship, or a relationship naming a stored
//! relationship by its `uid` as a party read shows it, commits the party
//! without them and each changed one as
//! a version of its own container, in one CONTRIBUTION (RM common
//! `master06-change_control_package.adoc` §Contributions). A relationship equal
//! to its stored head is no change, and one the party leaves out is kept. No
//! openEHR spec governs the split: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the relationship bodies a party write carries \
              and the stored heads they are judged against are canonical fragments"
)]

use std::borrow::Cow;

use serde_json::Value;

use crate::error::{Member, ServiceError, Violation};
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::is_membership;
use crate::party_binding::grants::caller::stored_alone;
use crate::service::FerroEhrService;
use crate::service::demographic::precondition::Precondition;
use crate::service::demographic::support;
use crate::service::demographic::types::PartyKind;
use crate::service::demographic::validate::{Container, relationship_source};
use crate::service::demographic::written::demographic_answer;
use crate::service::response::ServiceResponse;
use crate::service::version_update::WriteRequest;
use crate::versioning::Kind;
use crate::versioning::audit::{AuditInput, change_type};
use crate::versioning::body::{Body, decoded};
use crate::versioning::change::{Change, WriteEnvelope};
use crate::versioning::object_version_id::{TreeId, object_version_id, parse_object_version_id};
use crate::versioning::tree::{Tree, Typed};

/// A relationship of a party body the split judges: one the store keeps on
/// its own by its code, or one whose `uid` names a version.
struct Held {
    /// Its place in the party's `relationships`.
    ordinal: usize,
    /// Whether its code makes it a relationship of its own ([`stored_alone`]),
    /// or it is a `PERSON`'s membership of the mapped membership archetype.
    coded: bool,
    /// Its `uid`, when it carries one.
    uid: Option<String>,
    /// Its canonical value.
    body: Value,
}

/// What a relationship held in a party update becomes.
enum Fate {
    /// It stays in the party, as RM data with no container of its own.
    Inline,
    /// It equals its stored head: taken out, and nothing committed.
    Unchanged,
    /// A first version of a new relationship.
    Create(Body),
    /// A new version of the relationship `container`, which `tree` heads.
    Modify(VoId, TreeId, Body),
}

/// The relationships of `body`, a party of `kind`, the split judges under
/// the binding `mapping`.
fn held(body: &Body, kind: Kind, mapping: &BindingMapping) -> Vec<Held> {
    let membership = (kind == Kind::Person).then_some(mapping);
    match body.as_rm() {
        Some(rm) => scan(Typed::Object(rm), membership),
        None => body
            .canonical()
            .map_or_else(Vec::new, |party| scan(party, membership)),
    }
}

/// The relationships of `party` that are coded to be stored on their own, or
/// are of the membership archetype of `membership`, or name a version by
/// their `uid`.
fn scan<'a, T: Tree<'a>>(party: T, membership: Option<&BindingMapping>) -> Vec<Held> {
    party
        .get("relationships")
        .into_iter()
        .flat_map(Tree::items)
        .enumerate()
        .filter_map(|(ordinal, relationship)| {
            let coded = stored_alone(relationship).is_some()
                || membership.is_some_and(|mapping| is_membership(relationship, mapping));
            let uid = relationship.pointer_text("/uid/value").map(Cow::into_owned);
            // NOTE: a uid of another form is no version's, the legitimate absence of one.
            let versioned = uid
                .as_deref()
                .is_some_and(|uid| parse_object_version_id(uid).is_ok());
            (coded || versioned).then(|| Held {
                ordinal,
                coded,
                uid,
                body: relationship.to_value(),
            })
        })
        .collect()
}

/// `value` without its `uid`, the part of a relationship a party update and
/// its stored head are compared on.
fn content(mut value: Value) -> Value {
    if let Some(object) = value.as_object_mut() {
        object.remove("uid");
    }
    value
}

impl FerroEhrService {
    /// Commits `request` as a new version of the party `vo_id`, each
    /// relationship it holds that the store keeps on its own committed as a
    /// version of that relationship in the same CONTRIBUTION; `Err` hands
    /// `request` back, the unchanged ones taken out, when none changes.
    ///
    /// The party is judged as [`Self::commit_direct_update`] judges it. A
    /// relationship with no `uid` is a new one; a `uid` naming the head of a
    /// stored relationship whose source is the party makes a new version of
    /// it, an older one is `409`, any other on a coded relationship `422`.
    /// Each passes the checks of its own resource, and its refusal names it.
    ///
    /// # Errors
    /// The refusals in that order, the relationship and party checks', and
    /// the commit's.
    pub(super) async fn commit_party_apart(
        &self,
        (party, vo_id): (PartyKind, VoId),
        precondition: &Precondition,
        mut request: WriteRequest<Body>,
    ) -> Result<Result<ServiceResponse, WriteRequest<Body>>, ServiceError> {
        let kind = support::kind_of(party);
        let held = held(&request.data, kind, &self.binding);
        if held.is_empty() {
            return Ok(Err(request));
        }
        let tip = self.update_tip((kind, vo_id), precondition).await?;
        // NOTE: Regulation (EU) 2025/327 Art. 4(2), a SCIM client writes a party's identity
        // only, so it carries no relationship the store keeps on its own (#5622).
        if let Some(scim) = held.iter().find(|one| one.coded)
            && crate::party_binding::protect::provisioning_request()
        {
            return Err(ServiceError::not_permitted(format!(
                "relationships[{}]: a SCIM client writes a party's identity only; a relationship \
                 the store keeps on its own is written at /demographic/party_relationship under \
                 its own grant",
                scim.ordinal
            )));
        }
        let mut taken = Vec::new();
        let mut changes = Vec::new();
        for one in held {
            let ordinal = one.ordinal;
            match self.fate(kind, vo_id, one).await? {
                Fate::Inline => continue,
                Fate::Unchanged => {}
                Fate::Create(body) => changes.push((None, body)),
                Fate::Modify(container, tree, body) => {
                    changes.push((Some((container, tree)), body));
                }
            }
            taken.push(ordinal);
        }
        if !taken.is_empty() && request.signature.is_some() {
            return Err(ServiceError::content_invalid(
                Violation::new(
                    "a signed party version is stored as signed, so it holds no relationship \
                     the store keeps as a PARTY_RELATIONSHIP of its own: write those on their \
                     own resource",
                )
                .with_path("relationships"),
            ));
        }
        request.data.drop_relationships(&taken);
        if changes.is_empty() {
            return Ok(Err(request));
        }
        let tags = std::mem::take(&mut request.tags);
        let resolved = self
            .demographic_write_checks(
                kind,
                &request,
                Some(Container::Existing(vo_id)),
                (change_type::MODIFICATION, "PARTY update"),
            )
            .await?;
        let tree = TreeId::from_columns(tip.trunk_version, tip.branch_number, tip.branch_version);
        let update = Change::modify(
            vo_id,
            kind,
            request.data,
            Some(tree),
            None,
            resolved.envelope,
        );
        let mut set = vec![(resolved.audit.clone(), update)];
        set.extend(self.relationship_set(request.audit.as_ref(), changes)?);
        let committed = self
            .commit_party_set(&resolved.audit, set, Vec::new(), Some((vo_id, &tags)))
            .await?;
        let version = committed
            .versions
            .iter()
            .find(|version| version.vo_id == vo_id)
            .ok_or_else(|| {
                ServiceError::exception(format!(
                    "the CONTRIBUTION of a {} update landed no version of it",
                    kind.as_str()
                ))
            })?;
        let read_back = self.read_party(party, vo_id, Some(version.tree), None);
        Ok(Ok(demographic_answer(None, version, read_back).await))
    }

    /// The relationship versions of `changes`, each a new relationship or a
    /// new version of the one it names, under the caller's `audit`.
    ///
    /// # Errors
    /// The refusals of a supplied audit.
    fn relationship_set(
        &self,
        audit: Option<&openehr_its::rest::generated::common::UpdateAudit>,
        changes: Vec<(Option<(VoId, TreeId)>, Body)>,
    ) -> Result<Vec<(AuditInput, Change)>, ServiceError> {
        let created =
            self.commit_audit(audit, change_type::CREATION, "PARTY_RELATIONSHIP creation")?;
        let modified = self.commit_audit(
            audit,
            change_type::MODIFICATION,
            "PARTY_RELATIONSHIP update",
        )?;
        Ok(changes
            .into_iter()
            .map(|(target, body)| {
                let envelope = WriteEnvelope::default();
                match target {
                    None => (
                        created.clone(),
                        Change::create(Kind::PartyRelationship, body, None, envelope),
                    ),
                    Some((container, tree)) => (
                        modified.clone(),
                        Change::modify(
                            container,
                            Kind::PartyRelationship,
                            body,
                            Some(tree),
                            None,
                            envelope,
                        ),
                    ),
                }
            })
            .collect())
    }

    /// What `one`, held in an update of the party `vo_id` of `kind`, becomes.
    ///
    /// # Errors
    /// `422` for a source other than the party, a coded relationship's `uid`
    /// that names no stored relationship, one whose stored source is another
    /// party, and a body the relationship checks refuse; `409` for a `uid`
    /// that names a deleted relationship or a version that is not its head;
    /// each naming the relationship.
    async fn fate(&self, kind: Kind, vo_id: VoId, one: Held) -> Result<Fate, ServiceError> {
        let member = Member::Relationship(one.ordinal);
        let stored = match one.uid.as_deref() {
            Some(uid) => self.stored_relationship(uid).await?,
            None => None,
        };
        if !one.coded && stored.is_none() {
            return Ok(Fate::Inline);
        }
        relationship_source(
            kind.as_str(),
            (one.ordinal, &one.body),
            Container::Existing(vo_id),
        )?;
        let Some((container, read)) = stored else {
            if one.uid.is_some() {
                return Err(ServiceError::content_invalid(
                    Violation::new(
                        "names no stored relationship: a relationship of its own carries no \
                         uid until it is stored, and then the uid of its head",
                    )
                    .with_path("uid"),
                )
                .for_member(member));
            }
            return Ok(Fate::Create(
                self.relationship_body(one.body, member).await?,
            ));
        };
        if read.deleted() {
            return Err(ServiceError::conflict(format!(
                "names the relationship {container}, which is deleted"
            ))
            .for_member(member));
        }
        let held_by = read
            .canonical
            .pointer("/source/id/value")
            .and_then(Value::as_str)
            .and_then(crate::party_binding::derive::container);
        if held_by != Some(vo_id.0) {
            return Err(ServiceError::content_invalid(
                Violation::new(format!(
                    "names the relationship {container}, whose source is another party"
                ))
                .with_path("uid"),
            )
            .for_member(member));
        }
        if content(read.canonical.clone()) == content(one.body.clone()) {
            return Ok(Fate::Unchanged);
        }
        let head = object_version_id(container, &read.creating_system_id, read.tree);
        let named = one.uid.as_deref().unwrap_or_default();
        if !openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal(
            named, &head,
        ) {
            return Err(ServiceError::conflict(format!(
                "names version {named} of the relationship {container}, whose head is {head}: \
                 read the party again"
            ))
            .for_member(member));
        }
        let body = self.relationship_body(one.body, member).await?;
        Ok(Fate::Modify(container, read.tree, body))
    }

    /// The stored relationship the version `uid` names, with its head, when it
    /// names one.
    ///
    /// # Errors
    /// The read's storage error.
    async fn stored_relationship(
        &self,
        uid: &str,
    ) -> Result<Option<(VoId, crate::versioning::read::VersionRead)>, ServiceError> {
        // NOTE: a uid of another form names no stored version, the legitimate absence of one.
        let Ok((container, ..)) = parse_object_version_id(uid) else {
            return Ok(None);
        };
        let container = VoId(container);
        let read = support::load_ehrless(
            &self.demographic_pool,
            self.spec_profile,
            container,
            None,
            None,
            Some(Kind::PartyRelationship),
        )
        .await?;
        Ok(read.map(|read| (container, read)))
    }

    /// `value`, a relationship held in a party, read and checked as a
    /// `PARTY_RELATIONSHIP` written on its own resource would be.
    ///
    /// # Errors
    /// The decode's and the checks' refusals, naming `member`.
    async fn relationship_body(&self, value: Value, member: Member) -> Result<Body, ServiceError> {
        let body = decoded(Kind::PartyRelationship, content(value), false)
            .map_err(|error| error.for_member(member))?;
        self.demographic_body_check(Kind::PartyRelationship, &body, false, None)
            .await
            .map_err(|error| error.for_member(member))?;
        Ok(body)
    }
}

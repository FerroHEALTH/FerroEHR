// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Row I/O for the binding side table.
//!
//! A `PERSON` of a mapped template has a key row for each identifier at its
//! key selector, whose professional dates and representative flag say what
//! the `PERSON` is bound for; a `PERSON` that is neither binds as the person
//! themself (#6106). A professional `ROLE` is
//! a `ROLE` of the mapped role template listed in the `PERSON`'s `roles`
//! (RM demographic `org.openehr.rm.demographic.actor.adoc`, "Identifiers of
//! the Version container for each Role played by this Party"), whose
//! `performer` names the `PERSON`'s container
//! (`org.openehr.rm.demographic.role.adoc`) and whose head is `complete` or
//! `incomplete`; its `time_validity` is kept as dates, so whether it is live
//! is read at the request. A membership is an inline `PARTY_RELATIONSHIP`
//! of the source party (`master02-demographic_package.adoc` §Party
//! Relationships), and a representation a `PARTY_RELATIONSHIP` of its own
//! (`standalone`). No openEHR spec governs the side table or its SQL: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the stored canonical party bodies \
              a refill or a load derives the side table from"
)]

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use crate::access_policy::PolicyInForce;
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::{Facts, container};
use crate::party_binding::grants;
use crate::party_binding::joined;
use crate::party_binding::key_space;
use crate::party_binding::protect::judged::Judged;
use crate::party_binding::rows::{self, Professional, write_identifiers};
use crate::storage::error::StorageError;
use crate::storage::party_reverse;
use crate::storage::version_repo::gate::Prior;
use crate::versioning::change::Committed;
use crate::versioning::{Kind, SigningCtx};

mod conflict;
pub mod held;
mod last;
pub mod lost;
mod settle;
mod standalone;
mod wanted;

use conflict::selector_in_use;
use last::{with_last, with_prior};
use wanted::{GROUP_SELECTORS, PersonRows, group_rows, person_selectors, tombstones_of};

/// The `version_lifecycle_state` code of a logically deleted head.
const DELETED: &str = "523";
/// The parties one refill page derives.
const PAGE: i64 = 500;

/// The head of a party as the side table reads it.
#[derive(Debug)]
struct Head {
    /// The party's container.
    vo_id: Uuid,
    /// The head's `version_lifecycle_state` code.
    lifecycle_state: String,
    /// What the head's body holds; `None` for a head without one.
    facts: Option<Facts>,
    /// What the last version with a body holds, with its lifecycle state, for
    /// a deleted head: the key its tombstone keeps.
    last: Option<(String, Facts)>,
}

impl Head {
    /// The head as the grant rows read it.
    fn grant_head(&self) -> grants::store::GrantHead<'_> {
        grants::store::GrantHead {
            vo_id: self.vo_id,
            lifecycle_state: &self.lifecycle_state,
            facts: self.facts.as_ref(),
        }
    }

    /// What a live head of the template `template` holds; `None` for a
    /// deleted head, one without a body and one of another template.
    fn live_of(&self, template: &str) -> Option<&Facts> {
        if self.lifecycle_state == DELETED {
            return None;
        }
        self.facts
            .as_ref()
            .filter(|facts| facts.template.as_deref() == Some(template))
    }
}

/// What a party commit's guarded statement and gate read already did and
/// read of [`reindex_committed`]'s work (#6257).
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    /// The statement took the commit side of the key-space fill gate.
    key_space: bool,
    /// The statement brought the reverse-relationship index to the version.
    reverse: bool,
    /// The lifecycle state of the version when it became its object's
    /// head; `None` reads the head.
    head_lifecycle: Option<String>,
    /// What the gate read found of the versions before the commit; `None`
    /// reads them.
    pub(crate) prior: Option<Prior>,
}

impl Held {
    /// What the statement of a write carrying `party` held, its version the
    /// head in the lifecycle state `head_lifecycle`.
    pub(crate) fn of(
        party: Option<&crate::storage::version_repo::guarded::PartySync>,
        head_lifecycle: &str,
    ) -> Self {
        party.map_or_else(Self::default, |party| Self {
            key_space: party.key_space,
            reverse: party.reverse.is_some(),
            head_lifecycle: Some(head_lifecycle.to_owned()),
            prior: Some(party.prior.clone()),
        })
    }

    /// What a change of a CONTRIBUTION read of the versions before it,
    /// `prior`, its statement having done none of the rest (#7253).
    pub(crate) fn of_prior(prior: Prior) -> Self {
        Self {
            prior: Some(prior),
            ..Self::default()
        }
    }
}

/// Judges the party commit `committed` against the protection rules
/// ([`crate::party_binding::protect`]), then brings its reverse-relationship
/// index and side-table rows to its new head, on its commit transaction `tx`.
/// A `PARTY_RELATIONSHIP` of its own holds the one representation row it is,
/// when it carries the representation code ([`standalone::reindex`]).
///
/// `facts` is what the committed body holds, `None` for a logical delete: the
/// hooks read it and never the stored body (#5220). `done` names what the
/// commit's guarded statement already did.
///
/// # Errors
/// The protection refusals, the `409` of [`selector_in_use`], and a storage
/// failure.
pub(crate) async fn reindex_committed(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    committed: &Committed,
    facts: Option<&Facts>,
    done: Held,
) -> Result<(), ServiceError> {
    readable(ctx, facts)?;
    if !ctx.binding.is_empty() && !done.key_space {
        key_space::gate_shared(tx).await?;
    }
    if committed.kind == Kind::PartyRelationship {
        return standalone::committed(tx, ctx, committed, facts, done).await;
    }
    let prior = done.prior.as_ref();
    judge_party(tx, ctx, committed.into(), facts, prior).await?;
    let (lifecycle_state, trunk_head) = match done.head_lifecycle.clone() {
        Some(lifecycle_state) => (lifecycle_state, Some(committed.sys_version)),
        None => head_of(tx, committed.vo_id).await?,
    };
    let head = if trunk_head == Some(committed.sys_version) {
        Head {
            vo_id: committed.vo_id.0,
            lifecycle_state,
            facts: facts.cloned(),
            last: None,
        }
    } else {
        let mut heads = stored_heads(
            tx,
            ctx.binding,
            committed.kind,
            Some(&[committed.vo_id.0]),
            None,
        )
        .await?;
        match heads.pop() {
            Some(head) => head,
            None => return Ok(()),
        }
    };
    let head = match prior {
        Some(prior) => with_prior(ctx.binding, committed.kind, head, prior)?,
        None => with_last(tx, ctx.binding, committed.kind, head).await?,
    };
    let targets = head
        .facts
        .as_ref()
        .map_or(&[][..], |f| f.targets.as_slice());
    if !done.reverse {
        party_reverse::replace(tx, committed.vo_id, targets, committed.time_committed).await?;
    }
    settle::commit(tx, ctx.binding, committed.kind, &head)
        .await
        .map_err(selector_in_use)
}

/// Refuses a party version whose content, `facts`, says something of access
/// that cannot be read or that this CDR does not admit.
///
/// # Errors
/// The `422` of [`grants::caller::check_content`] and of
/// [`grants::caller::subject::check`].
fn readable(ctx: &SigningCtx<'_>, facts: Option<&Facts>) -> Result<(), ServiceError> {
    grants::caller::check_content(facts)?;
    grants::caller::subject::check(facts, &ctx.grants.namespace(), ctx.privacy)
}

/// Judges who writes the version `judged` of a party, holding `facts` (`None`
/// for a logical delete), whatever route brings it: the protection rules
/// ([`crate::party_binding::protect::check`]), the grants a `ROLE` may give
/// ([`grants::check_role`]) and the care writer's
/// ([`grants::caller::writer::check_care`]), then whether a merge nobody confirmed keeps the
/// `PERSON` from a sign-in ([`joined::check_person`]), so only whoever may write it is told.
///
/// # Errors
/// The refusals of those rules, the `403` of a patient's own credential, and a
/// storage failure.
async fn judge_party(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    judged: Judged,
    facts: Option<&Facts>,
    prior: Option<&Prior>,
) -> Result<(), ServiceError> {
    if crate::versioning::committer::person_commits() {
        // NOTE: RM common master04 §Audit Details, PARTY_SELF names the record
        // subject, and a demographic version has none (#5005).
        return Err(ServiceError::not_permitted(
            "a patient-context credential commits no demographic version: a demographic \
             version has no record subject for PARTY_SELF to name",
        ));
    }
    crate::party_binding::protect::check(tx, ctx.binding, judged, facts, prior).await?;
    if judged.kind == Kind::Role
        && let Some(facts) = facts
    {
        grants::check_role(tx, judged.vo_id.0, facts, ctx.grants).await?;
    }
    grants::caller::writer::check_care(tx, ctx.binding, judged, facts, prior).await?;
    if judged.kind == Kind::Person
        && let Some(facts) = facts
    {
        joined::check_person(tx, ctx, judged, facts, prior).await?;
    }
    Ok(())
}

/// Judges the received versions `bodies` of the party `vo_id` of `kind`, which
/// the store does not hold, as the party's own route judges the commit of each
/// ([`judge_party`]), before an import lands them. Every version is judged and
/// not the last alone, since any of them makes a policy party.
///
/// # Errors
/// The refusals of [`reindex_committed`] that judge a version, and a storage
/// failure.
pub(crate) async fn judge_received(
    conn: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    (kind, vo_id): (Kind, VoId),
    bodies: &[&Value],
) -> Result<(), ServiceError> {
    let first = Judged {
        kind,
        vo_id,
        sys_version: 1,
    };
    for body in bodies {
        let facts = Facts::of(kind, *body, ctx.binding);
        readable(ctx, Some(&facts))?;
        judge_party(conn, ctx, first, Some(&facts), Some(&Prior::default())).await?;
    }
    Ok(())
}

/// Rebuilds the reverse-relationship index of the party `vo_id` of `kind` from
/// its stored versions and brings its side-table rows to its stored head, on
/// `tx`: what an import or an archive load writes after the versions it lands.
/// A care relationship's head is judged against `policy`, the version the
/// caller confirmed before taking `tx`, as a commit judges it
/// ([`grants::caller::bounds::judge_stored`]).
///
/// # Errors
/// The refusals of the care relationship bounds, and a storage failure.
pub(crate) async fn reindex_stored(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    policy: &PolicyInForce,
    kind: Kind,
    vo_id: VoId,
) -> Result<(), ServiceError> {
    if !mapping.is_empty() {
        key_space::gate_shared(tx).await?;
    }
    party_reverse::rebuild(tx, vo_id).await?;
    let mut heads = stored_heads(tx, mapping, kind, Some(&[vo_id.0]), None).await?;
    let Some(head) = heads.pop() else {
        return Ok(());
    };
    if kind == Kind::PartyRelationship {
        let live = head
            .facts
            .as_ref()
            .filter(|_| head.lifecycle_state != DELETED);
        grants::caller::bounds::judge_stored(tx, policy, vo_id.0, live).await?;
        grants::store::write(tx, kind, head.grant_head()).await?;
        let facts = head.facts.filter(|_| head.lifecycle_state != DELETED);
        return Ok(standalone::reindex(tx, mapping, vo_id.0, facts.as_ref()).await?);
    }
    let head = with_last(tx, mapping, kind, head).await?;
    Ok(reindex_heads(tx, mapping, kind, vec![head]).await?)
}

/// What an import does after it lands the versions of `vo_id` of `kind`, on
/// `tx`: marks a demographic object one of whose versions is a policy party
/// ([`crate::party_binding::policy_mark::mark_stored`]), and brings a
/// demographic object's reverse-relationship index and a party's side-table
/// rows to its stored head ([`reindex_stored`]). An extract lands no
/// `PARTY_RELATIONSHIP` of its own, `X_VERSIONED_PARTY` being the "form of
/// `X_VERSIONED_OBJECT` for `PARTY` demographic object" (RM `ehr_extract`,
/// `X_VERSIONED_PARTY` class), so no care relationship meets `policy` here.
///
/// # Errors
/// The refusals of the care relationship bounds, and a storage failure.
pub(crate) async fn reindex_imported(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    policy: &PolicyInForce,
    kind: Kind,
    vo_id: VoId,
) -> Result<(), ServiceError> {
    if kind.is_demographic() {
        crate::party_binding::policy_mark::mark_stored(tx, Some(vo_id)).await?;
        reindex_stored(tx, mapping, policy, kind, vo_id).await?;
    }
    Ok(())
}

/// Rebuilds the reverse-relationship index and the side-table rows of the
/// party `vo_id`, whose stored kind is `kind`, loaded from an archive on `tx`.
///
/// A `ROLE` loaded after its `PERSON` rebuilds that `PERSON`'s rows, so the
/// rows do not depend on the order the archive holds the parties in. A party
/// with a policy version is marked ([`crate::party_binding::policy_mark::mark_stored`]).
///
/// # Errors
/// The refusals of the care relationship bounds, and a storage failure.
pub(crate) async fn reindex_loaded(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    policy: &PolicyInForce,
    kind: &str,
    vo_id: VoId,
) -> Result<(), ServiceError> {
    crate::party_binding::policy_mark::mark_stored(tx, Some(vo_id)).await?;
    match Kind::from_type(kind) {
        Some(kind) => reindex_stored(tx, mapping, policy, kind, vo_id).await,
        None => Ok(party_reverse::rebuild(tx, vo_id).await?),
    }
}

/// Writes the grant rows and the side-table rows of `heads`, each of
/// `kind`.
async fn reindex_heads(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    kind: Kind,
    heads: Vec<Head>,
) -> Result<(), StorageError> {
    for head in &heads {
        grants::store::write(tx, kind, head.grant_head()).await?;
    }
    if mapping.is_empty() {
        return Ok(());
    }
    match kind {
        Kind::Person => write_persons(tx, mapping, &heads, Scope::Heads { tombstones: true }).await,
        Kind::Role => write_performers(tx, mapping, &heads).await,
        Kind::Group => write_groups(tx, mapping, &heads).await,
        _ => Ok(()),
    }
}

/// Writes the rows of every `PERSON` a version of one of the `ROLE` heads
/// `heads` names as its performer, so a `ROLE` whose performer changed
/// rebuilds both.
async fn write_performers(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    heads: &[Head],
) -> Result<(), StorageError> {
    let mut performers = Vec::new();
    for head in heads {
        performers.extend(performers_of(tx, head.vo_id).await?);
    }
    performers.sort_unstable();
    performers.dedup();
    if performers.is_empty() {
        return Ok(());
    }
    let persons = stored_heads(tx, mapping, Kind::Person, Some(&performers), None).await?;
    write_persons(tx, mapping, &persons, Scope::Heads { tombstones: false }).await
}

/// Rebuilds every row of the side table from the party versions alone, on
/// `tx`.
///
/// Every row goes, and the rows of every party head come back, the
/// tombstones of the deleted `PERSON`s included, as the commits wrote them.
/// Every party with a policy version gets the mark it lacks
/// (`policy_mark::mark_stored`); no mark is cleared.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn refill(tx: &mut PgConnection, mapping: &BindingMapping) -> Result<(), StorageError> {
    crate::party_binding::fence::everyone(&mut *tx).await?;
    crate::party_binding::live::note_change();
    crate::party_binding::policy_mark::mark_stored(tx, None).await?;
    for statement in [
        "DELETE FROM binding_identifier",
        "DELETE FROM binding_membership",
        "DELETE FROM binding_representation",
    ] {
        sqlx::query(statement).execute(&mut *tx).await?;
    }
    refill_grants(tx, mapping).await?;
    standalone::refill(tx).await?;
    for kind in [Kind::Person, Kind::Group] {
        let mut after = None;
        loop {
            let page = stored_heads(tx, mapping, kind, None, after).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.vo_id);
            let mut heads = Vec::with_capacity(page.len());
            for head in page {
                heads.push(with_last(tx, mapping, kind, head).await?);
            }
            match kind {
                Kind::Person => {
                    write_persons(tx, mapping, &heads, Scope::Heads { tombstones: true }).await?;
                }
                _ => write_groups(tx, mapping, &heads).await?,
            }
        }
    }
    Ok(())
}

/// Rebuilds every grant row from the `ACTOR` and `ROLE` versions alone, on
/// `tx`, and stamps every party's grants.
///
/// `mapping` names the patient template, whose identifiers are rebuilt with them (#8881).
/// When the store had lost one of them, no number finds a patient until the Patient
/// Identity Registry was asked about them; after a change of the patient mapping only a
/// patient the feed knows and who had none is closed so.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, the unique violation of
/// two `AGENT`s naming one client included.
pub async fn refill_grants(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
) -> Result<(), StorageError> {
    crate::party_binding::fence::everyone(&mut *tx).await?;
    let changed = lost::changed(tx, mapping).await?;
    grants::caller::closed::mark(tx, changed).await?;
    grants::refill::clear(tx).await?;
    for kind in grants::store::HOLDERS {
        let mut after = None;
        loop {
            let page = stored_heads(tx, mapping, kind, None, after).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.vo_id);
            grants::refill::fill(tx, kind, page.iter().map(Head::grant_head)).await?;
        }
    }
    if grants::caller::closed::settle(tx, changed).await? {
        crate::service::demographic::identity_feed::standing::read_again(tx).await?;
    }
    lost::record(tx, mapping).await?;
    grants::refill::refilled(tx).await
}

/// Which rows [`write_persons`] writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope<'a> {
    /// Every row of the heads; with `tombstones`, the key of each deleted one
    /// is left as a tombstone.
    Heads {
        /// Whether a deleted head leaves its keys as tombstones.
        tombstones: bool,
    },
    /// The key rows and tombstones under one issuer alone: the online fill of
    /// that issuer's key space ([`crate::party_binding::key_space`]).
    KeySpace(&'a str),
}

impl Scope<'_> {
    /// Whether the identifier of `selector` under `issuer` is in scope.
    fn holds(self, selector: &str, issuer: &str) -> bool {
        match self {
            Self::Heads { .. } => true,
            Self::KeySpace(only) => selector == "key" && issuer == only,
        }
    }
}

/// Writes the key, `userName`, `externalId`, representation and membership
/// rows of the `PERSON` heads `heads` that `scope` holds, with the tombstones
/// it asks for.
///
/// A key row is written for every `PERSON` of a mapped template, with the
/// dates of the professional `ROLE`s it performs (RM demographic
/// `role.adoc`: a `ROLE` listed in `roles`, whose `performer` names the
/// `PERSON` and whose head is `complete` or `incomplete`) and whether it is
/// the source of a representation.
async fn write_persons(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    heads: &[Head],
    scope: Scope<'_>,
) -> Result<(), StorageError> {
    let parties: Vec<Uuid> = heads.iter().map(|h| h.vo_id).collect();
    let rows = PersonRows::of(mapping, heads, scope);
    let professional = professional(tx, mapping, &rows.listed).await?;
    let (selectors, tombstones) = person_selectors(scope);
    write_identifiers(tx, &parties, selectors, &rows.identifiers, &professional).await?;
    if selectors.1.is_none()
        && let Some(archetype) = mapping.membership.as_deref()
    {
        let members = rows::Members {
            all: &parties,
            archetype,
        };
        rows::write_memberships(tx, members).await?;
    }
    if tombstones {
        let mut rows = tombstones_of(mapping, heads);
        rows.retain(|row| scope.holds(row.selector, &row.issuer));
        rows::insert_tombstones(tx, &rows).await?;
    }
    rows::revive_keys(tx, &parties).await
}

/// Writes the key rows and tombstones under `issuer` of one page of the
/// `PERSON` heads after `after` in container order, on `tx`, returning the
/// last container of the page, `None` past the last page: one step of the
/// online fill of `issuer`'s key space.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure, the unique violation of
/// two `PERSON`s carrying one key under `issuer` included.
pub(crate) async fn fill_key_space(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    issuer: &str,
    after: Option<Uuid>,
) -> Result<Option<Uuid>, StorageError> {
    let page = stored_heads(tx, mapping, Kind::Person, None, after).await?;
    let Some(last) = page.last().map(|head| head.vo_id) else {
        return Ok(None);
    };
    let mut heads = Vec::with_capacity(page.len());
    for head in page {
        heads.push(with_last(tx, mapping, Kind::Person, head).await?);
    }
    write_persons(tx, mapping, &heads, Scope::KeySpace(issuer)).await?;
    Ok(Some(last))
}

/// The validities of the professional `ROLE`s among `listed`, each a `ROLE`
/// container and the `PERSON` that lists it: a `ROLE` of the professional
/// template whose head is `complete` or `incomplete` and whose `performer`
/// names that `PERSON`.
async fn professional(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    listed: &[(Uuid, Uuid)],
) -> Result<Vec<Professional>, StorageError> {
    let Some(template) = mapping.professional_role.as_deref() else {
        return Ok(Vec::new());
    };
    if listed.is_empty() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<Uuid> = listed.iter().map(|(role, _)| *role).collect();
    ids.sort_unstable();
    ids.dedup();
    let roles: BTreeMap<Uuid, Facts> = stored_heads(tx, mapping, Kind::Role, Some(&ids), None)
        .await?
        .into_iter()
        .filter(|head| matches!(head.lifecycle_state.as_str(), "532" | "553"))
        .filter_map(|head| Some((head.vo_id, head.facts?)))
        .filter(|(_, facts)| facts.template.as_deref() == Some(template))
        .collect();
    Ok(listed
        .iter()
        .filter_map(|(role, person)| {
            let facts = roles.get(role)?;
            let performer = facts.performer.as_deref().and_then(container)?;
            (performer == *person).then(|| Professional {
                party: *person,
                validity: facts.validity.clone(),
            })
        })
        .collect())
}

/// Writes the `externalId` and `displayName` rows of the `GROUP` heads
/// `heads`; a `GROUP`'s members hold their memberships themselves.
async fn write_groups(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    heads: &[Head],
) -> Result<(), StorageError> {
    let Some(identifiers) = group_rows(mapping, heads) else {
        return Ok(());
    };
    let groups: Vec<Uuid> = heads.iter().map(|h| h.vo_id).collect();
    write_identifiers(tx, &groups, (&GROUP_SELECTORS, None), &identifiers, &[]).await
}

/// The head's lifecycle state and version of the party `vo_id`.
async fn head_of(
    tx: &mut PgConnection,
    vo_id: VoId,
) -> Result<(String, Option<i32>), StorageError> {
    let row =
        sqlx::query("SELECT lifecycle_state, trunk_head_sys_version FROM vo_head WHERE vo_id = $1")
            .bind(vo_id)
            .fetch_one(&mut *tx)
            .await?;
    Ok((
        row.try_get("lifecycle_state")?,
        row.try_get("trunk_head_sys_version")?,
    ))
}

/// The heads of the parties of `kind` among `ids` (every party of
/// `kind` when `None`), after `after` in container order, one page at most,
/// each with what its body holds.
async fn stored_heads(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    kind: Kind,
    ids: Option<&[Uuid]>,
    after: Option<Uuid>,
) -> Result<Vec<Head>, StorageError> {
    let rows = sqlx::query(
        "SELECT h.vo_id, h.lifecycle_state, v.body FROM vo_head h \
         LEFT JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                            AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.kind = $1 AND ($2::uuid[] IS NULL OR h.vo_id = ANY($2::uuid[])) \
           AND ($3::uuid IS NULL OR h.vo_id > $3) \
         ORDER BY h.vo_id LIMIT $4",
    )
    .bind(kind.as_str())
    .bind(ids)
    .bind(after)
    .bind(PAGE)
    .fetch_all(&mut *tx)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let body: Option<String> = row.try_get("body")?;
        out.push(Head {
            vo_id: row.try_get("vo_id")?,
            lifecycle_state: row.try_get("lifecycle_state")?,
            facts: body
                .as_deref()
                .map(|body| parsed(kind, body, mapping))
                .transpose()?,
            last: None,
        });
    }
    Ok(out)
}

/// The `PERSON` containers every version of the `ROLE` `role` names as its
/// performer, so a `ROLE` whose performer changed rebuilds both.
async fn performers_of(tx: &mut PgConnection, role: Uuid) -> Result<Vec<Uuid>, StorageError> {
    let bodies: Vec<String> =
        sqlx::query_scalar("SELECT body FROM version WHERE vo_id = $1 AND body IS NOT NULL")
            .bind(role)
            .fetch_all(&mut *tx)
            .await?;
    let mut out = Vec::new();
    for body in bodies {
        let facts = parsed(Kind::Role, &body, &BindingMapping::default())?;
        out.extend(facts.performer.as_deref().and_then(container));
    }
    Ok(out)
}

/// What the stored body `body` of a party of `kind` holds.
///
/// # Errors
/// [`StorageError::BodyDecode`] when the stored body is no JSON, which a
/// committed version never is.
pub(crate) fn parsed(
    kind: Kind,
    body: &str,
    mapping: &BindingMapping,
) -> Result<Facts, StorageError> {
    let value: Value = serde_json::from_str(body).map_err(StorageError::body_decode)?;
    Ok(Facts::of(kind, &value, mapping))
}

/// Deletes every side-table row naming any of `vo_ids`, on the erasure
/// transaction `tx`: an erased party leaves no key, tombstone, membership,
/// representation, contact-erasure record or carried writer behind.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub async fn erase(tx: &mut PgConnection, vo_ids: &[VoId]) -> Result<(), StorageError> {
    crate::party_binding::fence::everyone(&mut *tx).await?;
    crate::party_binding::live::note_change();
    sqlx::query("DELETE FROM binding_identifier WHERE party_id = ANY($1)")
        .bind(vo_ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM binding_membership WHERE group_id = ANY($1) OR member_id = ANY($1)")
        .bind(vo_ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "DELETE FROM binding_representation \
         WHERE representative_id = ANY($1) OR subject_id = ANY($1)",
    )
    .bind(vo_ids)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM scim_contact_erasure WHERE party_id = ANY($1)")
        .bind(vo_ids)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM binding_carried_writer WHERE vo_id = ANY($1) OR writer_id = ANY($1)")
        .bind(vo_ids)
        .execute(&mut *tx)
        .await?;
    let ids: Vec<Uuid> = vo_ids.iter().map(|id| id.0).collect();
    grants::store::erase(tx, &ids).await?;
    crate::party_binding::fence::erase(tx, &ids).await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The side-table rows of a `PARTY_RELATIONSHIP` of its own: a
//! representation, named `represents`, with its basis, provider and writer
//! (#6079), a care relationship, whose caller fact is about its source
//! (#6055), with the end it takes from the access policy (#6073), and a
//! membership, whose caller fact and membership row are its source's
//! (#7192). A representation's row names its container, and the key row of
//! the `PERSON` it names as its source counts it; a membership's commit
//! rewrites the membership rows of the `PERSON` it names as its source. No
//! openEHR spec governs the side table: our own design.

use sqlx::PgConnection;
use uuid::Uuid;

use super::{DELETED, Held, Scope, head_of, stored_heads, write_persons};
use crate::error::ServiceError;
use crate::party_binding::BindingMapping;
use crate::party_binding::derive::Facts;
use crate::party_binding::grants;
use crate::party_binding::grants::store::GrantHead;
use crate::party_binding::joined;
use crate::party_binding::rows::{self, RepresentationRow};
use crate::party_binding::step::{self, Tag};
use crate::storage::error::StorageError;
use crate::storage::party_reverse;
use crate::versioning::change::Committed;
use crate::versioning::{Kind, SigningCtx};

/// Judges the commit `committed` of a standalone `PARTY_RELATIONSHIP` holding
/// `facts` (`None` for a logical delete) against the protection rules under
/// `mapping` and, for a care relationship, its writer's grant, then brings
/// its reverse-relationship index and, when it is the head, its representation
/// row and its care fact to it, on its commit transaction `tx`. `done` names
/// what the commit's guarded statement and gate read already did and read.
///
/// The rows go in ordered statements (#6257): the care relationship's end,
/// the retirement of its caller facts and of its representation row first,
/// as the caller fact it inserts reads that end, then the inserts; the facts
/// stamp follows when the facts changed.
///
/// # Errors
/// The protection refusals, the care writer's `403`, the care relationship
/// bounds' refusals, and a storage failure.
pub(super) async fn committed(
    tx: &mut PgConnection,
    ctx: &SigningCtx<'_>,
    committed: &Committed,
    facts: Option<&Facts>,
    done: Held,
) -> Result<(), ServiceError> {
    let mapping = ctx.binding;
    let prior = done.prior.as_ref();
    // NOTE: our own design (#7251), the delete of a relationship a party delete retires is
    // that delete's own, so it is judged by no rule of its own.
    let retired = facts.is_none()
        && crate::party_binding::protect::retire::retired(tx, committed, prior).await?;
    crate::party_binding::protect::check(tx, mapping, committed.into(), facts, prior).await?;
    let before =
        crate::party_binding::protect::membership::before(tx, mapping, committed, prior).await?;
    let changed = if retired {
        true
    } else {
        crate::party_binding::protect::representation(tx, mapping, committed, facts, prior).await?;
        crate::party_binding::protect::membership::membership(
            tx,
            mapping,
            committed,
            facts,
            before.as_ref(),
        )
        .await?;
        let changed =
            grants::caller::writer::check_care(tx, mapping, committed.into(), facts, prior).await?;
        // NOTE: our own design (#8869), after the rules on who may write it, so nobody else is told.
        if let Some(row) = representation_row(facts)
            && !crate::party_binding::protect::rekey::restores(committed.vo_id.0)
        {
            joined::check_representation(tx, mapping, row.representative, &row.representation)
                .await?;
        }
        changed
    };
    if !done.reverse {
        let targets = facts.map_or(&[][..], |f| f.targets.as_slice());
        party_reverse::replace(tx, committed.vo_id, targets, committed.time_committed).await?;
    }
    let (lifecycle_state, trunk_head) = match done.head_lifecycle {
        Some(lifecycle_state) => (lifecycle_state, Some(committed.sys_version)),
        None => head_of(tx, committed.vo_id).await?,
    };
    if trunk_head != Some(committed.sys_version) {
        return Ok(());
    }
    let container = committed.vo_id.0;
    let live = facts.filter(|_| lifecycle_state != DELETED);
    let judged = grants::caller::bounds::Head::from(committed);
    let end =
        grants::caller::bounds::verdict(tx, &ctx.access_policy, &judged, live, changed).await?;
    let head = GrantHead {
        vo_id: container,
        lifecycle_state: &lifecycle_state,
        facts,
    };
    let row = representation_row(facts);
    let (mut clear, mut fill) = grants::store::steps(Kind::PartyRelationship, head);
    clear.extend(end.step(container));
    clear.push(rows::retire_standalone(container, row.as_ref()));
    fill.push(rows::insert_standalone(container, row.as_ref()));
    crate::party_binding::live::note_change();
    let mut written = step::batch(tx, clear).await?;
    written.extend(step::batch(tx, fill).await?);
    grants::caller::store::finish(tx, grants::caller::store::changed(&written)).await?;
    let mut sources = step::parties(&written, Tag::Representatives);
    sources.extend(row.as_ref().map(|row| row.representative));
    represented(tx, mapping, sources).await?;
    let mut members: Vec<Uuid> = facts.and_then(|facts| facts.member).into_iter().collect();
    members.extend(before.and_then(|before| before.member));
    Ok(membered(tx, mapping, members).await?)
}

/// The representation row the standalone `PARTY_RELATIONSHIP` holding `facts`
/// (`None` for a deleted one) states; `None` when it represents no one.
fn representation_row(facts: Option<&Facts>) -> Option<RepresentationRow> {
    facts.and_then(|facts| {
        Some(RepresentationRow {
            representative: facts.representative?,
            representation: facts.representations.first()?.clone(),
        })
    })
}

/// Writes the representation row the standalone `PARTY_RELATIONSHIP`
/// `container` holds under `facts` (`None` for a deleted one), and brings the
/// rows of the `PERSON`s it names as its source, before and after, to their
/// heads, so a representative's key row counts it, on `tx`.
pub(super) async fn reindex(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    container: Uuid,
    facts: Option<&Facts>,
) -> Result<(), StorageError> {
    let row = representation_row(facts);
    crate::party_binding::live::note_change();
    let retired = rows::retire_standalone(container, row.as_ref())
        .run(tx)
        .await?;
    rows::insert_standalone(container, row.as_ref())
        .run(tx)
        .await?;
    let mut sources = step::parties(&retired, Tag::Representatives);
    sources.extend(row.as_ref().map(|row| row.representative));
    represented(tx, mapping, sources).await?;
    let members = facts.and_then(|facts| facts.member).into_iter().collect();
    membered(tx, mapping, members).await
}

/// Writes the membership rows of `members`, the `PERSON`s a membership
/// names as its source before and after, on `tx`
/// ([`rows::write_memberships`]).
async fn membered(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    mut members: Vec<Uuid>,
) -> Result<(), StorageError> {
    let Some(archetype) = mapping.membership.as_deref() else {
        return Ok(());
    };
    members.sort_unstable();
    members.dedup();
    let members = rows::Members {
        all: &members,
        archetype,
    };
    rows::write_memberships(tx, members).await
}

/// Brings the rows of the `PERSON`s `sources` a representation names as its
/// source, before and after, to their heads, on `tx`, so a representative's
/// key row counts it.
async fn represented(
    tx: &mut PgConnection,
    mapping: &BindingMapping,
    mut sources: Vec<Uuid>,
) -> Result<(), StorageError> {
    if mapping.is_empty() {
        return Ok(());
    }
    sources.sort_unstable();
    sources.dedup();
    if sources.is_empty() {
        return Ok(());
    }
    let persons = stored_heads(tx, mapping, Kind::Person, Some(&sources), None).await?;
    write_persons(tx, mapping, &persons, Scope::Heads { tombstones: false }).await
}

/// Writes the row of every standalone representation container that is not
/// deleted, on `tx`, before the `PERSON` rows that count them.
pub(super) async fn refill(tx: &mut PgConnection) -> Result<(), StorageError> {
    history(tx).await?;
    let mut after = None;
    loop {
        let page = stored_heads(
            tx,
            &BindingMapping::default(),
            Kind::PartyRelationship,
            None,
            after,
        )
        .await?;
        let Some(last) = page.last() else {
            break;
        };
        after = Some(last.vo_id);
        for head in page.iter().filter(|head| head.lifecycle_state != DELETED) {
            let Some(facts) = &head.facts else {
                continue;
            };
            reindex(tx, &BindingMapping::default(), head.vo_id, Some(facts)).await?;
        }
    }
    Ok(())
}

/// The versions [`history`] reads per page.
const HISTORY_PAGE: i64 = 500;

/// Writes a retired row for every representation any version of a
/// `PARTY_RELATIONSHIP` ever held, on `tx`, so a refill keeps
/// who once represented whom: a former representative is judged as one and
/// never as the patient (#5532). The live rows follow from the heads.
async fn history(tx: &mut PgConnection) -> Result<(), StorageError> {
    let mut after: (Uuid, i32) = (Uuid::nil(), -1);
    loop {
        let page: Vec<(Uuid, i32, String)> = sqlx::query_as(
            "SELECT v.vo_id, v.sys_version, v.body FROM version v \
             JOIN vo_head h ON h.tier = v.tier AND h.vo_id = v.vo_id \
             WHERE h.kind = 'PARTY_RELATIONSHIP' AND v.body IS NOT NULL \
               AND (v.vo_id, v.sys_version) > ($1, $2) \
               AND jsonb_path_exists(v.body::jsonb, \
                   '$.**?(@.code_string == \"represents\")') \
             ORDER BY v.vo_id, v.sys_version LIMIT $3",
        )
        .bind(after.0)
        .bind(after.1)
        .bind(HISTORY_PAGE)
        .fetch_all(&mut *tx)
        .await?;
        let Some((vo_id, sys_version, ..)) = page.last() else {
            return Ok(());
        };
        after = (*vo_id, *sys_version);
        let mut held: Vec<(RepresentationRow, Uuid)> = Vec::new();
        for (vo_id, _, body) in &page {
            let facts = super::parsed(Kind::PartyRelationship, body, &BindingMapping::default())?;
            let Some(representative) = facts.representative else {
                continue;
            };
            held.extend(facts.representations.iter().map(|representation| {
                let row = RepresentationRow {
                    representative,
                    representation: representation.clone(),
                };
                (row, *vo_id)
            }));
        }
        rows::write_history(tx, &held).await?;
    }
}

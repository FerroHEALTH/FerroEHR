// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an object of a store gives access to at this moment: what its next line
//! says, and what a replay compares its line with. No openEHR spec governs a
//! restore: our own design (#8361).

#![expect(
    clippy::disallowed_types,
    reason = "one attribute of a stored canonical body is read as it stands (#8361)"
)]

use serde_json::Value;
use sqlx::postgres::PgRow;
use sqlx::types::Json;
use sqlx::{PgConnection, Row as _};
use uuid::Uuid;

use super::access::{
    EMPTY, EhrAccess, Hold, MovedOut, POLICY, PartyAccess, PartyContent, Restriction, State,
};
use crate::party_binding::BindingMapping;
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;
use crate::versioning::Kind;

/// What the EHR `object` gives access to, or that it is a document of one, which is noted
/// for the journal once its content is erased. Its subject is named where `named` says so
/// or a version changed it, since who an EHR is of is no access that ended (GDPR
/// Art. 5(1)(c)).
pub(super) async fn ehr(
    tx: &mut PgConnection,
    object: Uuid,
    named: bool,
) -> Result<State, StorageError> {
    if object == EMPTY {
        return Ok(State::Empty);
    }
    if object == POLICY {
        return Ok(State::Policy);
    }
    let row = sqlx::query(
        "SELECT time_created, research_objected_at IS NOT NULL AS objects, \
                research_objection_ground, is_queryable, is_modifiable, ( \
           WITH RECURSIVE n AS ( \
             SELECT u.vo_id, u.to_ehr_id, u.moved_to FROM undone_merge_decision u \
              WHERE u.ehr_id = ehr.id AND u.decision = 'move' AND u.moved_to IS NOT NULL \
             UNION \
             SELECT n.vo_id, u.to_ehr_id, u.moved_to FROM n \
               JOIN undone_merge_decision u ON u.ehr_id = n.to_ehr_id \
                AND u.vo_id::text = split_part(n.moved_to, '::', 1) \
                AND u.decision = 'move' AND u.moved_to IS NOT NULL) \
           SELECT COALESCE(jsonb_agg(jsonb_build_object('document', m.vo_id, \
                    'to', m.to_ehr_id, 'became', m.moved_to) ORDER BY m.vo_id), '[]') FROM ( \
           SELECT n.vo_id, n.to_ehr_id, n.moved_to FROM n \
            WHERE n.to_ehr_id <> ehr.id AND NOT EXISTS ( \
                  SELECT 1 FROM undone_merge_decision u WHERE u.ehr_id = n.to_ehr_id \
                     AND u.vo_id::text = split_part(n.moved_to, '::', 1) \
                     AND u.decision = 'move' AND u.moved_to IS NOT NULL) \
           UNION ALL \
           SELECT b.vo_id, b.to_ehr_id, b.became FROM moved_document_back b \
            WHERE b.ehr_id = ehr.id AND b.dismissed_at IS NULL \
              AND NOT EXISTS (SELECT 1 FROM n WHERE n.vo_id = b.vo_id)) m) AS moved \
           FROM ehr WHERE id = $1",
    )
    .bind(object)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return no_ehr(tx, object).await;
    };
    let restrictions = sqlx::query(
        "SELECT id, vo_id, ground, requested_at, lifted_at FROM restriction \
          WHERE ehr_id = $1 ORDER BY requested_at, id",
    )
    .bind(object)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(restriction)
    .collect::<Result<_, _>>()?;
    // One placed by category comes with its document, so it is named once it is released.
    let holds = sqlx::query(
        "SELECT id, vo_id, withheld_at, withheld_until, released_at FROM access_delay \
          WHERE ehr_id = $1 AND withheld_until > now() \
            AND (basis = 'professional' OR released_at IS NOT NULL) \
          ORDER BY withheld_at, id",
    )
    .bind(object)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(hold)
    .collect::<Result<_, _>>()?;
    let subjects = attribute(&mut *tx, object, ("EHR_STATUS", !named), "subject").await?;
    let changed = subjects
        .windows(2)
        .any(|two| matches!(two, [one, next] if one != next));
    let subject = subjects.into_iter().next_back().flatten();
    let settings = attribute(tx, object, ("EHR_ACCESS", false), "settings").await?;
    // Where the last copy of each is: one that came back is not among them.
    let Json(moved) = row.try_get::<Json<Vec<MovedOut>>, _>("moved")?;
    Ok(State::Ehr(EhrAccess {
        created: instant(&row, "time_created")?,
        restrictions,
        holds,
        objects: row.try_get("objects")?,
        overridden: row.try_get("research_objection_ground")?,
        is_queryable: row.try_get("is_queryable")?,
        is_modifiable: row.try_get("is_modifiable")?,
        subject: subject.filter(|_| named || changed),
        settings: settings.into_iter().next_back().flatten(),
        moved,
    }))
}

/// What `object`, which is no EHR here, is: an erased EHR, a document, also an erased one
/// that no record names any more, or neither. An id of both is of the EHR (#8829).
/// An EHR whose register does not name what had moved on from it is [`State::Erased`].
async fn no_ehr(tx: &mut PgConnection, object: Uuid) -> Result<State, StorageError> {
    let (document, moves_named): (bool, Option<bool>) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM vo_head WHERE vo_id = $1) \
             OR EXISTS (SELECT 1 FROM document_deletion WHERE vo_id = $1), \
                (SELECT d.moves_named FROM ehr_deletion d WHERE d.ehr_id = $1)",
    )
    .bind(object)
    .fetch_one(&mut *tx)
    .await?;
    if document && moves_named.is_none() {
        return Ok(State::DocumentErased);
    }
    if moves_named != Some(true) {
        return Ok(State::Erased);
    }
    let moved_on = sqlx::query_as(
        "SELECT vo_id AS document, to_ehr_id AS \"to\", moved_to AS became \
           FROM undone_merge_decision \
          WHERE ehr_id = $1 AND decision = 'move' AND moved_to IS NOT NULL ORDER BY vo_id",
    )
    .bind(object)
    .fetch_all(tx)
    .await?;
    Ok(State::EhrErased { moved_on })
}

fn instant(row: &PgRow, column: &str) -> Result<jiff::Timestamp, sqlx::Error> {
    Ok(row.try_get::<jiff_sqlx::Timestamp, _>(column)?.to_jiff())
}

fn ended(row: &PgRow, column: &str) -> Result<Option<jiff::Timestamp>, sqlx::Error> {
    let at: Option<jiff_sqlx::Timestamp> = row.try_get(column)?;
    Ok(at.map(jiff_sqlx::Timestamp::to_jiff))
}

fn hold(row: &PgRow) -> Result<Hold, sqlx::Error> {
    Ok(Hold {
        id: row.try_get("id")?,
        object: row.try_get("vo_id")?,
        withheld_at: instant(row, "withheld_at")?,
        withheld_until: instant(row, "withheld_until")?,
        released_at: ended(row, "released_at")?,
    })
}

fn restriction(row: &PgRow) -> Result<Restriction, sqlx::Error> {
    Ok(Restriction {
        id: row.try_get("id")?,
        object: row.try_get("vo_id")?,
        ground: row.try_get("ground")?,
        requested_at: instant(row, "requested_at")?,
        lifted_at: ended(row, "lifted_at")?,
    })
}

/// The canonical text of the attribute `name` in the newest version of the object of
/// `kind` in `ehr`, or in every one, oldest first; `None` where a version has none.
async fn attribute(
    tx: &mut PgConnection,
    ehr: Uuid,
    (kind, every): (&str, bool),
    name: &str,
) -> Result<Vec<Option<String>>, StorageError> {
    let rows = sqlx::query(
        "SELECT v.body FROM vo_head h JOIN version v ON v.vo_id = h.vo_id \
          WHERE h.ehr_id = $1 AND h.kind = $2 AND ($3 OR v.sys_version = h.trunk_head_sys_version) \
          ORDER BY v.sys_version",
    )
    .bind(ehr)
    .bind(kind)
    .bind(every)
    .fetch_all(tx)
    .await?;
    let mut texts = Vec::with_capacity(rows.len());
    for row in &rows {
        let body: Option<Value> = body_of(row, "body")?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(StorageError::body_decode)?;
        let held = body.as_ref().and_then(|body| body.get(name));
        texts.push(held.map(Value::to_string));
    }
    Ok(texts)
}

/// What the party or the relationship `object` gives access to, as `mapping` reads it.
pub(super) async fn party(
    tx: &mut PgConnection,
    object: Uuid,
    mapping: &BindingMapping,
) -> Result<State, StorageError> {
    if object == EMPTY {
        return Ok(State::Empty);
    }
    let row = sqlx::query(
        "SELECT v.kind, v.lifecycle_state, v.body, \
                (SELECT a.time_committed FROM version f \
                   JOIN commit_audit_facts a ON a.id = f.commit_audit_id \
                  WHERE f.vo_id = h.vo_id ORDER BY f.sys_version LIMIT 1) AS created \
           FROM vo_head h \
           JOIN version v ON v.vo_id = h.vo_id AND v.sys_version = h.trunk_head_sys_version \
          WHERE h.vo_id = $1",
    )
    .bind(object)
    .fetch_optional(tx)
    .await?;
    let Some(row) = row else {
        return Ok(State::Erased);
    };
    let kind = Kind::from_type(&row.try_get::<String, _>("kind")?);
    let body: Option<Value> = body_of(&row, "body")?
        .map(|text| serde_json::from_str(&text))
        .transpose()
        .map_err(StorageError::body_decode)?;
    let content = match (kind, body) {
        (Some(kind), Some(body)) => Some(PartyContent::of(kind, &body, mapping)?),
        _ => None,
    };
    Ok(State::Party(PartyAccess {
        created: instant(&row, "created")?,
        lifecycle_state: row.try_get("lifecycle_state")?,
        content,
    }))
}

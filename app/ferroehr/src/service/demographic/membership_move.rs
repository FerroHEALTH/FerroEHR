// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The upgrade step that stores apart the memberships a party head holds in
//! its `relationships` (#7192).
//!
//! A membership is stored one by one, as a `PARTY_RELATIONSHIP` of its own
//! (draft access control package, The Relationship Store, AC-7), and a party
//! holds none (`party_binding::grants::caller::stored_alone`). A
//! store written before holds them in their member's head: a coded
//! `member_of` in a `PERSON`, an `ORGANISATION` or a `GROUP`, and a `PERSON`'s
//! relationship of the binding's membership archetype. Each such head gets a
//! new version without them and each membership a first version of its own,
//! in one CONTRIBUTION per party committed by the server, in the head's
//! lifecycle state, each keeping the writer of the version that held it. The
//! step runs once, at boot, while migration
//! `party/0021_membership_relationships.sql` leaves it pending, and again
//! after an archive load; a party it moved holds no membership any more, so a
//! run cut short is run again from where it stopped. No openEHR spec governs an upgrade: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the stored canonical party bodies the step \
              reads and the relationship fragments it stores on their own"
)]

use serde_json::Value;
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::derive::is_membership;
use crate::party_binding::grants::caller::is_care;
use crate::service::FerroEhrService;
use crate::storage::error::StorageError;
use crate::versioning::Kind;
use crate::versioning::audit::change_type;
use crate::versioning::body::decoded;
use crate::versioning::change::{self, Change, WriteEnvelope};
use crate::versioning::lifecycle::state;
use crate::versioning::object_version_id::TreeId;

/// The step's row in `party_pending_step`.
const STEP: &str = "memberships_apart";
/// The session advisory lock that keeps one replica on the step at a time.
const LOCK: i64 = 0x6665_7272_6f37_3139;
/// The party heads one page of the scan reads.
const PAGE: i64 = 200;

/// One party head the scan read: its container, kind, lifecycle state, tree
/// and body.
struct Head {
    vo_id: Uuid,
    kind: Kind,
    lifecycle_state: String,
    tree: TreeId,
    body: Value,
}

impl FerroEhrService {
    /// Stores apart the memberships every party head holds, when migration
    /// `party/0021_membership_relationships.sql` left the step pending;
    /// returns how many parties it moved.
    ///
    /// A replica that finds another on the step waits for it and then finds
    /// nothing pending. A party whose move is refused is logged by its
    /// container and the step stays pending, so the next boot tries it
    /// again; every other party is moved.
    ///
    /// # Errors
    /// A storage failure.
    pub async fn store_memberships_apart(&self) -> Result<usize, ServiceError> {
        let mut lock = crate::db::acquire::acquire(&self.demographic_pool).await?;
        if !pending(&mut lock).await? {
            return Ok(0);
        }
        sqlx::query("SELECT pg_advisory_lock($1)")
            .bind(LOCK)
            .execute(&mut *lock)
            .await
            .map_err(StorageError::from)?;
        let moved = self.move_pending(&mut lock).await;
        sqlx::query("SELECT pg_advisory_unlock($1)")
            .bind(LOCK)
            .execute(&mut *lock)
            .await
            .map_err(StorageError::from)?;
        moved
    }

    /// Runs the step again, as the server, after an archive load landed
    /// party versions, which an archive written before holds memberships in;
    /// returns how many parties it moved.
    ///
    /// # Errors
    /// As [`Self::store_memberships_apart`].
    pub(in crate::service) async fn store_loaded_memberships_apart(
        &self,
    ) -> Result<usize, ServiceError> {
        {
            let mut conn = crate::db::acquire::acquire(&self.demographic_pool).await?;
            sqlx::query("INSERT INTO party_pending_step (step) VALUES ($1) ON CONFLICT DO NOTHING")
                .bind(STEP)
                .execute(&mut *conn)
                .await
                .map_err(StorageError::from)?;
        }
        crate::versioning::committer::with_committer(None, self.store_memberships_apart()).await
    }

    /// The step under the lock held on `lock`: every page of party heads,
    /// then the pending row deleted when no move was refused.
    async fn move_pending(&self, lock: &mut sqlx::PgConnection) -> Result<usize, ServiceError> {
        if !pending(lock).await? {
            return Ok(0);
        }
        let (mut moved, mut refused) = (0, 0_usize);
        let mut after = Uuid::nil();
        loop {
            let page = heads(lock, after).await?;
            let Some(last) = page.last() else {
                break;
            };
            after = last.vo_id;
            for head in page {
                let vo_id = head.vo_id;
                match self.move_one(head).await {
                    Ok(true) => moved += 1,
                    Ok(false) => {}
                    Err(error) => {
                        refused += 1;
                        tracing::error!(
                            party = %vo_id,
                            %error,
                            "a party's memberships could not be stored as relationships of \
                             their own: the upgrade step stays pending and runs again at the \
                             next boot"
                        );
                    }
                }
            }
        }
        if refused == 0 {
            sqlx::query("DELETE FROM party_pending_step WHERE step = $1")
                .bind(STEP)
                .execute(&mut *lock)
                .await
                .map_err(StorageError::from)?;
        }
        if moved > 0 {
            tracing::info!(
                parties = moved,
                "stored the memberships held in party versions as relationships of their own"
            );
        }
        Ok(moved)
    }

    /// Commits `head` without its memberships and each of them as a
    /// relationship of its own, in one CONTRIBUTION; `false` when it holds
    /// none.
    async fn move_one(&self, head: Head) -> Result<bool, ServiceError> {
        let memberships: Vec<(usize, Value)> = head
            .body
            .get("relationships")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, relationship)| self.held_membership(head.kind, relationship))
            .map(|(ordinal, relationship)| (ordinal, relationship.clone()))
            .collect();
        if memberships.is_empty() {
            return Ok(false);
        }
        let incomplete = matches!(
            head.lifecycle_state.as_str(),
            state::INCOMPLETE | state::ABANDONED
        );
        let ordinals: Vec<usize> = memberships.iter().map(|(ordinal, _)| *ordinal).collect();
        let mut party = decoded(head.kind, head.body, incomplete)?;
        party.drop_relationships(&ordinals);
        let envelope = WriteEnvelope {
            lifecycle_state: Some(head.lifecycle_state),
            ..WriteEnvelope::default()
        };
        let mut changes = vec![Change::modify(
            VoId(head.vo_id),
            head.kind,
            party,
            Some(head.tree),
            None,
            envelope,
        )];
        for (_, mut relationship) in memberships {
            if let Some(object) = relationship.as_object_mut() {
                object.remove("uid");
            }
            changes.push(Change::create(
                Kind::PartyRelationship,
                decoded(Kind::PartyRelationship, relationship, false)?,
                None,
                WriteEnvelope::default(),
            ));
        }
        let audit = self.audit(
            change_type::MODIFICATION,
            "memberships stored as relationships of their own",
        );
        let changes = changes
            .into_iter()
            .map(|change| (audit.clone(), change))
            .collect();
        let mut conn = self.recorded_conn(&self.demographic_pool).await?;
        let mut tx = conn.begin().await.map_err(StorageError::from)?;
        let writer =
            crate::party_binding::grants::caller::store::carried::writer(&mut tx, head.vo_id)
                .await?;
        let committed = change::commit_contribution(
            &mut tx,
            None,
            None,
            &audit,
            (changes, Vec::new(), None),
            &self.signing_ctx(),
        )
        .await?;
        // NOTE: draft decision procedure, Writing Relationships, a moved membership keeps the
        // writer of the party version that held it, so one its member wrote still admits nothing.
        let carried: Vec<(Uuid, i32)> = committed
            .versions
            .iter()
            .filter(|version| version.kind == Kind::PartyRelationship)
            .map(|version| (version.vo_id.0, version.sys_version))
            .collect();
        crate::party_binding::grants::caller::store::carried::carry_writer(
            &mut tx, writer, &carried,
        )
        .await?;
        let facts = crate::system_log::recorder::WriteFacts::of_parties(&committed);
        self.commit_recorded(tx, &facts, Vec::new()).await?;
        Ok(true)
    }

    /// Whether `relationship`, held by a party of `kind`, is a membership the
    /// store keeps on its own: coded `member_of`, or a `PERSON`'s of the
    /// binding's membership archetype.
    fn held_membership(&self, kind: Kind, relationship: &Value) -> bool {
        is_care(relationship)
            || (kind == Kind::Person && is_membership(relationship, &self.binding))
    }
}

/// Whether the step is pending, read on `conn`.
async fn pending(conn: &mut sqlx::PgConnection) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM party_pending_step WHERE step = $1)")
            .bind(STEP)
            .fetch_one(&mut *conn)
            .await?,
    )
}

/// The live `PERSON`, `ORGANISATION` and `GROUP` heads after `after` in
/// container order whose body holds `relationships`, one page.
async fn heads(conn: &mut sqlx::PgConnection, after: Uuid) -> Result<Vec<Head>, StorageError> {
    let rows: Vec<(Uuid, String, String, i32, i32, i32, String)> = sqlx::query_as(
        "SELECT h.vo_id, h.kind, h.lifecycle_state, v.trunk_version, v.branch_number, \
                v.branch_version, v.body \
         FROM vo_head h \
         JOIN version v ON v.tier = h.tier AND v.vo_id = h.vo_id \
                       AND v.sys_version = h.trunk_head_sys_version \
         WHERE h.kind IN ('PERSON', 'ORGANISATION', 'GROUP') AND h.vo_id > $1 \
           AND v.body IS NOT NULL AND (v.body::jsonb) ? 'relationships' \
         ORDER BY h.vo_id LIMIT $2",
    )
    .bind(after)
    .bind(PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut heads = Vec::with_capacity(rows.len());
    for (vo_id, kind, lifecycle_state, trunk, branch, branch_version, body) in rows {
        let Some(kind) = Kind::from_type(&kind) else {
            continue;
        };
        heads.push(Head {
            vo_id,
            kind,
            lifecycle_state,
            tree: TreeId::from_columns(trunk, branch, branch_version),
            body: serde_json::from_str(&body).map_err(StorageError::BodyDecode)?,
        });
    }
    Ok(heads)
}

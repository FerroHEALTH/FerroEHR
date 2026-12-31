// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `items` references of a `FOLDER` tree a caller may not read: left out
//! of every read, and put back by a write.
//!
//! `FOLDER.items` names versioned objects by reference (RM common
//! `folder.adoc`), so a reference to an object the access decision withholds
//! would name it. A read leaves such a reference out, and beside it each
//! `local` one that names no object of this store, so that the two read alike
//! and an answer does not tell whether an object is here. The caller then writes
//! a tree without it, so the commit puts each one back where the stored tree
//! holds it: in the folder of the same `uid`, else of the same name and
//! `archetype_node_id` under the same parent, else in the nearest ancestor
//! that is left, after the reference it followed. No openEHR spec governs
//! this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the stored FOLDER is the canonical fragment the \
              commit rendered once, served and compared as it is stored"
)]

use std::collections::BTreeSet;

use serde_json::Value;
use sqlx::PgConnection;

use crate::aql::cell::Cell;
use crate::aql::exec::QueryResult;
use crate::aql::ir::{QueryIr, Source};
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_facts::Unread;
use crate::storage::ehr_repo::{Restriction, restriction_and_revision};
use crate::storage::version_repo::folder::current_body;
use crate::storage::version_repo::import::lock_containers;
use crate::system_log::access_context::access_delay_enforced_on;
use crate::system_log::event::{AuditEvent, EventActionCode};
use crate::versioning::Kind;
use crate::versioning::audit::AuditInput;
use crate::versioning::body::Body;
use crate::versioning::change::Change;

use super::named_objects::ensure_settings_held;

/// The name the access log gives a client signature a write of a `FOLDER` did
/// not store, since it does not sign the tree the write committed. Only a
/// reader of the EHR's access log sees it: the client's answer is that of any
/// update.
pub(in crate::service) const UNSIGNED: &str = "directory-signature-not-stored";

/// The references a write of one stored `FOLDER` puts back.
#[derive(Debug, Default)]
pub(in crate::service) struct Kept {
    /// The stored tree, `None` for one that holds no hidden reference.
    stored: Option<Value>,
    /// The objects the stored tree names that the caller does not read.
    unread: Unread,
}

impl Kept {
    /// Puts the stored tree's hidden references back into `body`, the
    /// `FOLDER` a write commits. A `signature` its client sent does not sign
    /// the tree once one is back, so it is taken out, and the answer says
    /// whether one was.
    ///
    /// # Errors
    /// The fault of a tree that no longer reads as a `FOLDER`.
    pub(in crate::service) fn put_into(
        &self,
        body: Body,
        signature: &mut Option<String>,
    ) -> Result<(Body, bool), ServiceError> {
        let Some(stored) = &self.stored else {
            return Ok((body, false));
        };
        let incomplete = matches!(body, Body::Canonical(_));
        let mut tree = body.into_canonical();
        let unsigned = put_back(stored, &mut tree, &self.unread) && signature.take().is_some();
        let body = crate::versioning::body::decoded(Kind::Folder, tree, incomplete)?;
        Ok((body, unsigned))
    }
}

impl FerroEhrService {
    /// Whether the running request's access to `ehr_id` is decided per object,
    /// so a part of the record may be hidden from it.
    ///
    /// # Errors
    /// As [`Self::ehr_verdict`].
    pub(in crate::service) async fn judged_by_object(
        &self,
        ehr_id: EhrId,
    ) -> Result<bool, ServiceError> {
        let by_object = match crate::access_eval::condition::current() {
            _ if access_delay_enforced_on(ehr_id) => true,
            Some(access) => self.ehr_verdict(&access, ehr_id).await?.item_dependent(),
            None => false,
        };
        self.seams.before_objects_judged().await;
        Ok(by_object)
    }

    /// Leaves out of `folder`, a `FOLDER` of `ehr_id`, every reference to an
    /// object the running request may not read, or to none; whether there was one.
    ///
    /// # Errors
    /// As [`Self::judged_by_object`], and the read of the objects.
    pub(in crate::service) async fn leave_hidden_out(
        &self,
        ehr_id: EhrId,
        folder: &mut Value,
    ) -> Result<bool, ServiceError> {
        if !self.judged_by_object(ehr_id).await? {
            return Ok(false);
        }
        let named = named(folder);
        if named.is_empty() {
            return Ok(false);
        }
        let mut conn = acquire(&self.pool).await?;
        let unread = self.unread_of(&mut conn, &named).await?;
        Ok(leave_out(folder, &unread))
    }

    /// [`Self::leave_hidden_out`] of `version`, a resolved `VERSION` of
    /// `ehr_id`, when it holds a `FOLDER`. A version that had a reference left
    /// out carries no `signature`, nor does the original an import wraps:
    /// neither signs what is served.
    ///
    /// # Errors
    /// As [`Self::leave_hidden_out`].
    pub(in crate::service) async fn leave_hidden_out_of_version(
        &self,
        ehr_id: EhrId,
        version: &mut Value,
    ) -> Result<(), ServiceError> {
        let at = if version.get("item").is_some() {
            "/item/data"
        } else {
            "/data"
        };
        let Some(data) = version
            .pointer_mut(at)
            .filter(|data| data.get("_type").and_then(Value::as_str) == Some("FOLDER"))
        else {
            return Ok(());
        };
        if !self.leave_hidden_out(ehr_id, data).await? {
            return Ok(());
        }
        for signed in ["", "/item"] {
            if let Some(members) = version.pointer_mut(signed).and_then(Value::as_object_mut) {
                members.remove("signature");
            }
        }
        Ok(())
    }

    /// Judges the EHRs `result`, the answer of `ir`, serves
    /// ([`Self::judge_served_ehrs`]), and leaves the references to objects the
    /// caller may not read out of every whole `FOLDER` a cell holds
    /// ([`Self::leave_hidden_out`]). The rows may be of several EHRs, each
    /// judged before its objects are.
    ///
    /// # Errors
    /// As [`Self::ehr_verdict`], and the read of the objects.
    pub(in crate::service) async fn settle_served(
        &self,
        ir: &QueryIr,
        result: &mut QueryResult,
    ) -> Result<(), ServiceError> {
        self.judge_served_ehrs(result).await?;
        let folders =
            |source: &Source| matches!(source, Source::Rm(rm) if rm.rm_type.contains("FOLDER"));
        let Some(access) = crate::access_eval::condition::current() else {
            return Ok(());
        };
        if !ir.sources.iter().any(folders) {
            return Ok(());
        }
        let mut trees: Vec<(usize, usize, Value)> = Vec::new();
        for (row, cells) in result.rows.iter().enumerate() {
            for (column, cell) in cells.iter().enumerate() {
                let value = cell.to_value();
                if value.get("_type").and_then(Value::as_str) == Some("FOLDER") {
                    trees.push((row, column, value));
                }
            }
        }
        let named: BTreeSet<VoId> = trees.iter().flat_map(|(_, _, tree)| named(tree)).collect();
        if named.is_empty() {
            return Ok(());
        }
        let named: Vec<VoId> = named.into_iter().collect();
        let ehrs: BTreeSet<EhrId> = self
            .object_access_facts(&named)
            .await?
            .iter()
            .filter_map(|facts| facts.ehr_id)
            .collect();
        let unsettled: Vec<EhrId> = ehrs
            .iter()
            .copied()
            .filter(|ehr_id| access.unsettled(*ehr_id))
            .collect();
        // The query judged each of these without its subject, which its objects are compared by.
        for (ehr_id, entry) in self.ehr_access_entries(&unsettled).await? {
            if entry.settings.is_some() {
                access.mark_stale(ehr_id);
                return Err(ServiceError::access_refreshing());
            }
            access.judge_ehr(ehr_id, &entry).await?;
        }
        for ehr_id in ehrs {
            self.ehr_verdict(&access, ehr_id).await?;
        }
        self.seams.before_objects_judged().await;
        let mut unread = self
            .unread_of(&mut *acquire(&self.pool).await?, &named)
            .await?;
        // A cell does not say whose EHR it is of, so one that is judged by the object
        // decides for all the answer serves.
        let mut by_object = result.ehrs_unnamed;
        for (ehr, _) in &result.served_ehrs {
            by_object = by_object || self.judged_by_object(EhrId(*ehr)).await?;
        }
        if !by_object {
            unread.unknown.clear();
        }
        for (row, column, mut tree) in trees {
            if leave_out(&mut tree, &unread)
                && let Some(cell) = result
                    .rows
                    .get_mut(row)
                    .and_then(|cells| cells.get_mut(column))
            {
                *cell = Cell::of_jsonb(&tree);
            }
        }
        Ok(())
    }

    /// What a write of the stored `FOLDER` `vo_id` keeps, judged on the
    /// write's own connection, for a caller whose access is decided per object
    /// ([`Self::judged_by_object`]).
    ///
    /// # Errors
    /// The read of the stored tree or of the objects it names.
    pub(in crate::service) async fn kept_of_folder(
        &self,
        conn: &mut PgConnection,
        vo_id: VoId,
    ) -> Result<Kept, ServiceError> {
        let stored: Option<Value> = current_body(conn, vo_id)
            .await?
            .map(|text| serde_json::from_str(&text))
            .transpose()
            .map_err(|e| ServiceError::internal("read a stored FOLDER body", e))?;
        let asked = stored.as_ref().map_or_default(named);
        if asked.is_empty() {
            return Ok(Kept::default());
        }
        let unread = self.unread_of(conn, &asked).await?;
        Ok(Kept {
            stored: stored.filter(|_| unread != Unread::default()),
            unread,
        })
    }
}

impl FerroEhrService {
    /// Puts the hidden references of each stored `FOLDER` that `changes`, the
    /// members of one CONTRIBUTION, modify back into its new
    /// version ([`Kept::put_into`]). Answers the access-log record of each
    /// client signature that is not stored for it ([`UNSIGNED`]), and the
    /// restriction and settings the set is judged by: none for a set without
    /// such a `FOLDER`, or one that writes settings or the subject itself.
    ///
    /// # Errors
    /// `access-refreshing` for settings other than those the request judged the
    /// EHR on, [`Self::kept_of_folder`] and [`Kept::put_into`].
    pub(in crate::service) async fn keep_hidden_references(
        &self,
        conn: &mut PgConnection,
        ehr_id: EhrId,
        changes: &mut [(AuditInput, Change)],
    ) -> Result<(Vec<AuditEvent>, Option<Restriction>), ServiceError> {
        let mut records = Vec::new();
        let folder = |change: &Change| {
            matches!(
                change,
                Change::Modify {
                    kind: Kind::Folder,
                    ..
                }
            )
        };
        if !changes.iter().any(|(_, change)| folder(change)) {
            return Ok((records, None));
        }
        // The wait for another writer ends before the settings the set is judged by are read.
        let objects = changes
            .iter()
            .filter_map(|(_, change)| change.target_vo_id());
        lock_containers(&mut *conn, objects).await?;
        let found = restriction_and_revision(&mut *conn, ehr_id).await?;
        ensure_settings_held(ehr_id, &found)?;
        let settles = |change: &Change| matches!(change.kind(), Kind::EhrAccess | Kind::EhrStatus);
        let found = (!changes.iter().any(|(_, change)| settles(change))).then_some(found);
        if !self.judged_by_object(ehr_id).await? {
            return Ok((records, found));
        }
        for (_, change) in changes {
            let Change::Modify {
                vo_id,
                kind: Kind::Folder,
                body,
                signature,
                ..
            } = change
            else {
                continue;
            };
            let kept = self.kept_of_folder(conn, *vo_id).await?;
            let sent = std::mem::replace(body, Body::Canonical(Value::Null));
            let (whole, unsigned) = kept.put_into(sent, signature)?;
            *body = whole;
            if unsigned && self.audit_enabled() {
                records.push(self.mark_record(
                    EventActionCode::Update,
                    ehr_id,
                    Some(*vo_id),
                    UNSIGNED,
                ));
            }
        }
        Ok((records, found))
    }
}

/// The versioned objects the tree `folder` names by a reference, each once.
fn named(folder: &Value) -> Vec<VoId> {
    let mut found = BTreeSet::new();
    collect(folder, &mut found);
    found.into_iter().collect()
}

/// Adds the objects `folder` and its sub-folders name to `found`.
fn collect(folder: &Value, found: &mut BTreeSet<VoId>) {
    found.extend(items(folder).iter().filter_map(target));
    for sub in folders(folder) {
        collect(sub, found);
    }
}

/// The objects the stored `FOLDER` text `folder` and its sub-folders name.
///
/// # Errors
/// The fault of a text that does not parse.
pub(in crate::service) fn named_in(folder: &str) -> Result<BTreeSet<VoId>, ServiceError> {
    let tree: Value = serde_json::from_str(folder)
        .map_err(|e| ServiceError::internal("read a stored FOLDER body", e))?;
    let mut found = BTreeSet::new();
    collect(&tree, &mut found);
    Ok(found)
}

/// The objects the `FOLDER` tree `former` names and the tree `now` does not, both
/// canonical JSON text.
///
/// # Errors
/// The fault of a stored tree that does not read.
pub(in crate::service) fn references_gone(
    former: &str,
    now: &str,
) -> Result<Vec<VoId>, ServiceError> {
    Ok(named_in(former)?
        .difference(&named_in(now)?)
        .copied()
        .collect())
}

/// Removes every reference `unread` covers from the tree `folder`, and answers
/// whether it held one. A folder left with no reference carries
/// no `items`, as one that never had any.
fn leave_out(folder: &mut Value, unread: &Unread) -> bool {
    let mut left_out = false;
    if let Some(items) = folder.get_mut("items").and_then(Value::as_array_mut) {
        let before = items.len();
        items.retain(|item| !unread_by(item, unread));
        left_out = items.len() != before;
        if left_out
            && items.is_empty()
            && let Some(members) = folder.as_object_mut()
        {
            members.remove("items");
        }
    }
    if let Some(subs) = folder.get_mut("folders").and_then(Value::as_array_mut) {
        for sub in subs {
            left_out |= leave_out(sub, unread);
        }
    }
    left_out
}

/// Puts every reference `unread` covers that the tree `stored` holds back into
/// the tree `sent`, and answers whether there was one.
fn put_back(stored: &Value, sent: &mut Value, unread: &Unread) -> bool {
    put_folder_back(stored, &[], sent, unread)
}

/// Puts the hidden references of the stored `folder` back into the folder of
/// `tree` at `place`, then those of its sub-folders; whether there was one.
fn put_folder_back(folder: &Value, place: &[usize], tree: &mut Value, unread: &Unread) -> bool {
    let mut put = false;
    let mut at = 0;
    for item in items(folder) {
        let present = |tree: &Value| {
            let held = at_place(tree, place).map_or(&[][..], items);
            held.iter().position(|held| held == item)
        };
        if let Some(found) = present(tree) {
            at = found.saturating_add(1);
        } else if unread_by(item, unread) {
            insert(tree, place, at, item.clone());
            put = true;
            at = at.saturating_add(1);
        }
    }
    for sub in folders(folder) {
        let matched = match_of(sub, place, tree);
        let place = matched.as_deref().unwrap_or(place);
        put |= put_folder_back(sub, place, tree, unread);
    }
    put
}

/// The place in `tree` of the folder that is the stored `folder`, whose
/// parent is at `parent`: the one of its `uid` wherever it stands, else the
/// child of `parent` of its name and `archetype_node_id` that names no other
/// `uid`.
fn match_of(folder: &Value, parent: &[usize], tree: &Value) -> Option<Vec<usize>> {
    if let Some(uid) = uid(folder)
        && let Some(found) = of_uid(uid, tree, &mut Vec::new())
    {
        return Some(found);
    }
    let same = |other: &Value| {
        name(other) == name(folder)
            && other.get("archetype_node_id") == folder.get("archetype_node_id")
            && (uid(other).is_none() || uid(folder).is_none())
    };
    let index = folders(at_place(tree, parent)?).iter().position(same)?;
    let mut place = parent.to_vec();
    place.push(index);
    Some(place)
}

/// The place under `folder` of the folder whose `uid` is `uid`; `place` is
/// that of `folder`.
fn of_uid(wanted: &str, folder: &Value, place: &mut Vec<usize>) -> Option<Vec<usize>> {
    if uid(folder) == Some(wanted) {
        return Some(place.clone());
    }
    for (index, sub) in folders(folder).iter().enumerate() {
        place.push(index);
        let found = of_uid(wanted, sub, place);
        place.pop();
        if found.is_some() {
            return found;
        }
    }
    None
}

/// The folder of `tree` at `place`.
fn at_place<'a>(tree: &'a Value, place: &[usize]) -> Option<&'a Value> {
    place
        .iter()
        .try_fold(tree, |folder, index| folders(folder).get(*index))
}

/// Inserts `item` at `at` in the `items` of the folder of `tree` at `place`.
fn insert(tree: &mut Value, place: &[usize], at: usize, item: Value) {
    let folder = place.iter().try_fold(tree, |folder, index| {
        folder
            .get_mut("folders")
            .and_then(|subs| subs.get_mut(*index))
    });
    let Some(members) = folder.and_then(Value::as_object_mut) else {
        return;
    };
    let held = members
        .entry("items")
        .or_insert_with(|| Value::Array(Vec::new()));
    if held.is_null() {
        *held = Value::Array(Vec::new());
    }
    if let Some(items) = held.as_array_mut() {
        items.insert(at.min(items.len()), item);
    }
}

/// The `items` of `folder`.
fn items(folder: &Value) -> &[Value] {
    folder
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The sub-folders of `folder`.
fn folders(folder: &Value) -> &[Value] {
    folder
        .get("folders")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The `name` of `folder`.
fn name(folder: &Value) -> Option<&str> {
    folder.pointer("/name/value").and_then(Value::as_str)
}

/// The `uid` of `folder`.
fn uid(folder: &Value) -> Option<&str> {
    folder.pointer("/uid/value").and_then(Value::as_str)
}

/// Whether `item`, an `OBJECT_REF`, names an object of `unread`: a hidden one in
/// whatever namespace, and an unknown one as `local`, since a reference into
/// another namespace names nothing this store would hold (BASE base types
/// `object_ref.adoc`).
fn unread_by(item: &Value, unread: &Unread) -> bool {
    let local = item.get("namespace").and_then(Value::as_str) == Some("local");
    target(item)
        .is_some_and(|id| unread.hidden.contains(&id) || local && unread.unknown.contains(&id))
}

/// The versioned object whose uid `item`, an `OBJECT_REF`, holds, whatever
/// namespace it names: the uid alone gives a hidden object away. `None` for a
/// reference with no uid.
fn target(item: &Value) -> Option<VoId> {
    let id = item.pointer("/id/value").and_then(Value::as_str)?;
    // NOTE: our own design, an id that is no uid names no object this store can hold.
    VoId::from_uid_head(id).ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use uuid::Uuid;

    use super::*;

    fn vo(n: u128) -> VoId {
        VoId(Uuid::from_u128(n))
    }

    fn item(n: u128) -> Value {
        json!({ "_type": "OBJECT_REF", "namespace": "local", "type": "VERSIONED_COMPOSITION",
                "id": { "_type": "HIER_OBJECT_ID", "value": vo(n).0.to_string() } })
    }

    fn folder(name: &str, items: &[u128], folders: &[Value]) -> Value {
        let mut folder = json!({ "_type": "FOLDER", "archetype_node_id": "at0001",
            "name": { "_type": "DV_TEXT", "value": name } });
        if !items.is_empty() {
            folder["items"] = items.iter().map(|n| item(*n)).collect();
        }
        if !folders.is_empty() {
            folder["folders"] = folders.to_vec().into();
        }
        folder
    }

    fn with_uid(mut folder: Value, uid: &str) -> Value {
        folder["uid"] = json!({ "_type": "HIER_OBJECT_ID", "value": uid });
        folder
    }

    /// A tree in which every even object is hidden.
    fn stored() -> Value {
        folder(
            "root",
            &[2, 1, 4, 3],
            &[
                folder("a", &[6, 5], &[folder("deep", &[8], &[])]),
                folder("b", &[7, 10], &[]),
            ],
        )
    }

    fn hidden() -> Unread {
        Unread {
            hidden: [2, 4, 6, 8, 10].map(vo).into(),
            unknown: BTreeSet::new(),
        }
    }

    /// `stored` as a caller reads it.
    fn read(stored: &Value) -> Value {
        let mut read = stored.clone();
        leave_out(&mut read, &hidden());
        read
    }

    /// `sent` with every reference put back.
    fn written(stored: &Value, sent: &Value) -> Value {
        let mut tree = sent.clone();
        put_back(stored, &mut tree, &hidden());
        tree
    }

    #[test]
    fn a_read_names_no_hidden_object_and_keeps_the_rest() {
        let expected = folder(
            "root",
            &[1, 3],
            &[
                folder("a", &[5], &[folder("deep", &[], &[])]),
                folder("b", &[7], &[]),
            ],
        );
        assert_eq!(read(&stored()), expected);
        assert_eq!(named(&read(&stored())), [1, 3, 5, 7].map(vo));
    }

    #[test]
    fn a_tree_read_and_written_back_is_the_stored_one() {
        assert_eq!(written(&stored(), &read(&stored())), stored());
    }

    #[test]
    fn a_tree_that_hides_nothing_is_left_as_it_is() {
        let mut tree = folder("root", &[1, 3], &[]);
        assert!(!leave_out(&mut tree, &hidden()));
        assert_eq!(tree, folder("root", &[1, 3], &[]));
        let stored = tree.clone();
        assert!(!put_back(&stored, &mut tree, &hidden()));
        assert_eq!(tree, stored);
    }

    #[test]
    fn a_change_of_the_caller_stays_beside_what_is_put_back() {
        let sent = folder(
            "root",
            &[3, 9],
            &[folder("a", &[5], &[folder("deep", &[], &[])])],
        );
        let expected = folder(
            "root",
            &[2, 4, 3, 9, 10],
            &[folder("a", &[6, 5], &[folder("deep", &[8], &[])])],
        );
        let tree = written(&stored(), &sent);
        let mut kept = named(&tree);
        kept.sort_unstable();
        assert_eq!(kept, [2, 3, 4, 5, 6, 8, 9, 10].map(vo));
        assert_eq!(tree["folders"], expected["folders"]);
        assert!(
            items(&tree).contains(&item(10)),
            "the reference of the removed folder is in its parent: {tree}"
        );
    }

    #[test]
    fn a_folder_with_a_uid_is_found_where_it_was_moved_and_renamed() {
        let stored = folder(
            "root",
            &[],
            &[
                with_uid(folder("a", &[2], &[]), "f-1"),
                folder("b", &[1], &[]),
            ],
        );
        let sent = folder(
            "root",
            &[],
            &[folder(
                "b",
                &[1],
                &[with_uid(folder("renamed", &[], &[]), "f-1")],
            )],
        );
        let tree = written(&stored, &sent);
        assert_eq!(
            tree["folders"][0]["folders"][0],
            with_uid(folder("renamed", &[2], &[]), "f-1")
        );
    }

    #[test]
    fn a_new_folder_of_the_same_name_and_another_uid_is_not_the_stored_one() {
        let stored = folder("root", &[], &[with_uid(folder("a", &[2], &[]), "f-1")]);
        let sent = folder("root", &[], &[with_uid(folder("a", &[], &[]), "f-2")]);
        let tree = written(&stored, &sent);
        assert_eq!(items(&tree), [item(2)], "it goes to the parent");
    }

    /// A hidden object and one the store does not hold are left out and put back
    /// alike; a reference into another namespace stays.
    #[test]
    fn an_unknown_local_object_reads_as_a_hidden_one() {
        let unread = Unread {
            hidden: [2].map(vo).into(),
            unknown: [4, 6].map(vo).into(),
        };
        let mut stored = folder("root", &[2, 4, 6, 1], &[]);
        stored["items"][2]["namespace"] = json!("elsewhere.example");
        let mut read = stored.clone();
        assert!(leave_out(&mut read, &unread));
        assert_eq!(named(&read), [1, 6].map(vo));
        assert!(put_back(&stored, &mut read, &unread));
        assert_eq!(read, stored);
    }

    #[test]
    fn a_reference_is_hidden_by_its_uid_whatever_namespace_it_names() {
        let mut tree = folder("root", &[2], &[]);
        tree["items"][0]["namespace"] = json!("elsewhere.example");
        assert!(leave_out(&mut tree, &hidden()));
        assert_eq!(tree, folder("root", &[], &[]));
    }
}

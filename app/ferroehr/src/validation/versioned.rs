// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The RM rules a commit judges against what the repository already holds:
//! the `VERSIONED_COMPOSITION` cross-version invariants, the resolvability of
//! a `FOLDER`'s local item references, and the template a COMPOSITION
//! declares.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): service-surface signatures over stored canonical \
              fragments and dynamic shapes"
)]

use std::collections::BTreeSet;

use crate::versioning::body::Body;
use openehr_base::validate::InvariantViolation;
use serde_json::Value;
use sqlx::PgConnection;

use crate::error::{ServiceError, Violation};
use crate::ids::{EhrId, VoId};
use crate::validation::category::code;

/// `VERSIONED_COMPOSITION` cross-version invariants, enforced against the
/// FIRST stored version's root (RM ehr `versioned_composition.adoc`):
///
/// - `Archetype_node_id_valid`: every version's `data.archetype_node_id`
///   equals the first version's — a versioned composition cannot switch
///   archetype;
/// - `Persistent_validity`: every version's `is_persistent` equals the first
///   version's — the persistence category (`431|persistent|`) is fixed for
///   the container's life.
///
/// With them runs [`ensure_same_template`] against the version `follows`, the
/// ordinal of the one the update supersedes, off the same read. The caller has
/// judged that version to be the latest of an object of its own EHR, so a
/// refusal shows nothing of another's.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the violated invariant, or on another
/// template (→ 422); [`ServiceError::Database`] if the read fails.
pub(crate) async fn check_versioned_composition_invariants(
    tx: &mut PgConnection,
    (vo_id, follows): (VoId, i32),
    body: &Body,
) -> Result<(), ServiceError> {
    // NOTE: no openEHR spec governs the `spec_profile` gate — our own
    // design/extension: this write-path read compares two root fields and
    // serves nothing, so it stays ungated.
    let Some((archetype, category, template)) =
        crate::storage::node_repo::first_root_and_template(tx, vo_id, follows).await?
    else {
        return Ok(());
    };
    ensure_same_template(template.as_deref(), body.template_id())?;
    check_versioned_composition_first_root(Some((archetype, category)), body)
}

/// Refuse an update declaring a different template than the version it
/// supersedes, a semantic `422`.
///
/// NOTE: CNF master07 `update_composition-wrong_template` has the update that references a
/// different template refused with "an error related to the `template_id` mismatch".
///
/// RM ehr `versioned_composition.adoc` itself pins `archetype_node_id` and
/// `is_persistent` alone. Another version of one template has another
/// `template_id`, so it is refused too; the status is our own choice.
///
/// # Errors
/// [`ServiceError::Unprocessable`] on a template-id mismatch.
pub(crate) fn ensure_same_template(
    stored: Option<&str>,
    incoming: Option<&str>,
) -> Result<(), ServiceError> {
    match (stored, incoming) {
        (Some(stored), Some(incoming)) if stored != incoming => Err(ServiceError::content_invalid(
            Violation::new(format!(
                "is {incoming} on the update, but the stored composition was committed \
                 against template {stored} (template_id mismatch)"
            ))
            .with_path("COMPOSITION.archetype_details.template_id"),
        )),
        _ => Ok(()),
    }
}

/// The pure half of [`check_versioned_composition_invariants`]: compare the
/// incoming root against the first stored version's `(archetype_node_id,
/// category code)` pair, already read — the direct update path threads it off
/// its merged pre-read instead of paying a second statement.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming the violated invariant (→ 422).
pub(crate) fn check_versioned_composition_first_root(
    first_root: Option<(Option<String>, Option<String>)>,
    body: &Body,
) -> Result<(), ServiceError> {
    let Some((first_ani, first_category)) = first_root else {
        // No stored content version (e.g. every prior version deleted) — no
        // first-version root to compare against.
        return Ok(());
    };
    let incoming_ani = body.archetype_node_id();
    if let (Some(stored), Some(incoming)) = (first_ani.as_deref(), incoming_ani)
        && stored != incoming
    {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "{incoming:?} differs from the versioned object's first version {stored:?}"
            ))
            .with_path("COMPOSITION.archetype_node_id")
            .with_invariant("VERSIONED_COMPOSITION.Archetype_node_id_valid"),
        ));
    }
    let incoming_category = body.category_code();
    if let (Some(stored), Some(incoming)) = (first_category.as_deref(), incoming_category)
        && (stored == code::PERSISTENT) != (incoming == code::PERSISTENT)
    {
        return Err(ServiceError::content_invalid(
            Violation::new(format!(
                "{incoming} changes the persistence of the versioned object \
                 (first version: {stored}) — is_persistent is fixed across versions"
            ))
            .with_path("COMPOSITION.category")
            .with_invariant("VERSIONED_COMPOSITION.Persistent_validity"),
        ));
    }
    Ok(())
}

/// A `FOLDER.items` `OBJECT_REF` whose `namespace` claims THIS system, with
/// its RM instance path, for target resolution.
pub(crate) struct LocalItemRef {
    path: String,
    namespace: String,
    id_value: String,
}

/// Every `items` reference in the FOLDER commit body `folder` whose
/// `namespace` is `local` or this server's own system id, with its RM
/// instance path; none for a body of another kind.
pub(crate) fn local_item_refs(folder: &Body, system_id: &str) -> Vec<LocalItemRef> {
    let mut out = Vec::new();
    match folder {
        Body::Folder(rm) => collect_typed_item_refs(rm, system_id, "", &mut out),
        Body::Canonical(view) => collect_local_item_refs(view, system_id, "", &mut out),
        _ => {}
    }
    out
}

/// [`collect_local_item_refs`] over a typed FOLDER tree.
fn collect_typed_item_refs(
    folder: &openehr_rm::prelude::Folder,
    system_id: &str,
    at: &str,
    out: &mut Vec<LocalItemRef>,
) {
    use openehr_base::prelude::ObjectRef;
    for (i, item) in folder.items.iter().flatten().enumerate() {
        let (namespace, id_value) = match item {
            ObjectRef::AccessGroupRef(r) => (&r.namespace, object_id_value(&r.id)),
            ObjectRef::LocatableRef(r) => (&r.namespace, r.id.value()),
            ObjectRef::PartyRef(r) => (&r.namespace, object_id_value(&r.id)),
            ObjectRef::ObjectRef(r) => (&r.namespace, object_id_value(&r.id)),
        };
        if namespace != "local" && namespace != system_id {
            continue;
        }
        out.push(LocalItemRef {
            path: format!("{at}/items[{i}]"),
            namespace: namespace.clone(),
            id_value: id_value.to_owned(),
        });
    }
    for (i, sub) in folder.folders.iter().flatten().enumerate() {
        collect_typed_item_refs(sub, system_id, &format!("{at}/folders[{i}]"), out);
    }
}

/// The `value` of an `OBJECT_ID` of any of its kinds.
pub(crate) fn object_id_value(id: &openehr_base::prelude::ObjectId) -> &str {
    use openehr_base::prelude::ObjectId;
    match id {
        ObjectId::ArchetypeId(id) => &id.value,
        ObjectId::GenericId(id) => &id.value,
        ObjectId::HierObjectId(id) => id.value(),
        ObjectId::ObjectVersionId(id) => id.value(),
        ObjectId::TemplateId(id) => &id.value,
        ObjectId::TerminologyId(id) => &id.value,
    }
}

/// Collect every `items` reference in the FOLDER tree whose `namespace` is
/// `local` or this server's own system id, with its RM instance path.
fn collect_local_item_refs(folder: &Value, system_id: &str, at: &str, out: &mut Vec<LocalItemRef>) {
    if let Some(items) = folder.get("items").and_then(Value::as_array) {
        for (i, item) in items.iter().enumerate() {
            let namespace = item
                .get("namespace")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if namespace != "local" && namespace != system_id {
                continue;
            }
            out.push(LocalItemRef {
                path: format!("{at}/items[{i}]"),
                namespace: namespace.to_owned(),
                id_value: item
                    .get("id")
                    .and_then(|id| id.get("value"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            });
        }
    }
    if let Some(folders) = folder.get("folders").and_then(Value::as_array) {
        for (i, sub) in folders.iter().enumerate() {
            collect_local_item_refs(sub, system_id, &format!("{at}/folders[{i}]"), out);
        }
    }
}

/// The versioned-object root of an `OBJECT_REF.id` value — the uid before any
/// `::` qualification — when it is a uid this store can hold.
fn item_ref_root(id_value: &str) -> Option<uuid::Uuid> {
    // NOTE: `Result → Option` is the decision here (reliability.md class): a
    // non-UUID root is a legitimately unresolvable id, reported by the caller
    // as an unresolvable reference — not a swallowed defect.
    VoId::from_uid_head(id_value).ok().map(|vo_id| vo_id.0)
}

/// Refuse a FOLDER commit whose `items` contain a reference that CLAIMS this
/// system but does not resolve to a versioned object in `ehr_id`, or names one
/// of `hidden`, the objects the caller may not read, which is answered alike.
///
/// Applies to every lifecycle state — an unresolvable local reference is
/// *wrong* data, not *missing* data, so the `553|incomplete|` relaxation (RM
/// common master06 §Incomplete Content: "data may be missing, but it may not
/// be wrong") never reaches it. The reference's `type` facet is deliberately
/// not judged: BASE admits any ancestor name and `ANY` there.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] naming every unresolvable local
/// reference at its tree path (→ 422).
pub(crate) async fn check_folder_item_refs<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    ehr_id: EhrId,
    refs: &[LocalItemRef],
    hidden: &BTreeSet<VoId>,
) -> Result<(), ServiceError> {
    if refs.is_empty() {
        return Ok(());
    }
    let mut known =
        crate::storage::ehr_repo::existing_vo_roots(executor, ehr_id, &item_ref_roots(refs))
            .await?;
    known.retain(|id| !hidden.contains(&VoId(*id)));
    judge_folder_item_refs(ehr_id, refs, &known)
}

/// The versioned-object roots `refs` name, which a FOLDER commit's gate read
/// reads the existing ones of.
pub(crate) fn item_ref_roots(refs: &[LocalItemRef]) -> Vec<uuid::Uuid> {
    refs.iter()
        .filter_map(|item| item_ref_root(&item.id_value))
        .collect()
}

/// [`check_folder_item_refs`] judged on `known`, the roots of `refs` that
/// exist as versioned objects in `ehr_id`.
///
/// # Errors
/// [`ServiceError::ValidationFailed`] naming every unresolvable local
/// reference at its tree path (→ 422).
pub(crate) fn judge_folder_item_refs(
    ehr_id: EhrId,
    refs: &[LocalItemRef],
    known: &[uuid::Uuid],
) -> Result<(), ServiceError> {
    // NOTE: no released openEHR text constrains FOLDER.items resolvability
    // (BASE object_ref.adoc; no ITS-REST directory 422) — own-design safety
    // net, register AMB-211: refs claiming this system must resolve.
    let violations: Vec<InvariantViolation> = refs
        .iter()
        .filter(|item| !item_ref_root(&item.id_value).is_some_and(|root| known.contains(&root)))
        .map(|item| {
            InvariantViolation::at(
                &item.path,
                format!(
                    "is an OBJECT_REF claiming this system (namespace {:?}) whose target \
                     {:?} does not resolve to a versioned object in EHR {ehr_id}; a \
                     reference into this system must resolve — foreign-namespace \
                     references are accepted unchecked",
                    item.namespace, item.id_value
                ),
            )
        })
        .collect();
    if violations.is_empty() {
        return Ok(());
    }
    Err(ServiceError::ValidationFailed(violations))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{collect_local_item_refs, item_ref_root};

    /// The `items` walker collects exactly the THIS-system namespaces
    /// (`local` + the configured system id), skips foreign and `unknown`
    /// ones, and recurses with `/folders[i]/items[j]` paths.
    #[test]
    fn local_item_ref_walker_classifies_namespaces_and_paths() {
        let item = |namespace: &str, id: &str| {
            json!({
                "_type": "OBJECT_REF",
                "namespace": namespace,
                "type": "VERSIONED_COMPOSITION",
                "id": { "_type": "HIER_OBJECT_ID", "value": id }
            })
        };
        let folder = json!({
            "_type": "FOLDER",
            "name": { "_type": "DV_TEXT", "value": "root" },
            "items": [
                item("local", "a"),
                item("my.system.id", "b"),
                item("unknown", "c"),
                item("this.system", "d"),
            ],
            "folders": [{
                "_type": "FOLDER",
                "name": { "_type": "DV_TEXT", "value": "sub" },
                "items": [ item("local", "e") ]
            }]
        });
        let mut out = Vec::new();
        collect_local_item_refs(&folder, "this.system", "", &mut out);
        let collected: Vec<(&str, &str)> = out
            .iter()
            .map(|r| (r.path.as_str(), r.id_value.as_str()))
            .collect();
        assert_eq!(
            collected,
            [
                ("/items[0]", "a"),
                ("/items[3]", "d"),
                ("/folders[0]/items[0]", "e"),
            ]
        );
    }

    /// `item_ref_root` takes the uid before any `::` qualification and only
    /// accepts a uid this store can hold.
    #[test]
    fn item_ref_root_extracts_the_versioned_object_root() {
        let root = "0192b1c2-aaaa-7bbb-8ccc-0123456789ab";
        let versioned = format!("{root}::some.system::2");
        assert_eq!(
            item_ref_root(&versioned)
                .expect("qualified uid resolves")
                .to_string(),
            root
        );
        assert_eq!(
            item_ref_root(root).expect("bare uid resolves").to_string(),
            root
        );
        assert_eq!(item_ref_root("not-a-uuid"), None);
        assert_eq!(item_ref_root(""), None);
    }
}

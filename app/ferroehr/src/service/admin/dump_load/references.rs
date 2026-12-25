// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a load says of a record that names a party nobody holds (#8167).
//!
//! An archive of a repository in use reads each record at a moment of its
//! own, so an EHR can name a party that was removed before the dump reached
//! the parties. Such a record loads, since its content is what its author
//! committed, and the load reports it with the parties it misses. A reference
//! into another namespace names a party of another system and is no concern of
//! the archive's. No openEHR spec governs the archive: our own design.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::{ArchiveReader, AttestationRow, AuditRow, Manifest, VersionRecord, archive_refusal};
use crate::error::ServiceError;
use crate::ids::VoId;
use crate::party_binding::derive::container;
use crate::service::FerroEhrService;
use crate::service::admin::types::DumpLoadFailReport;
use crate::storage::dump_repo;

/// How many missing parties one report names; it counts the rest.
const NAMED: usize = 5;

/// The parties and party relationships the archive's demographic segments
/// hold.
///
/// # Errors
/// The [`ServiceError::BadRequest`] of a segment that is absent or does not
/// parse, and `file_not_writable`.
pub(super) fn archived_parties(
    archive: &mut ArchiveReader,
    dir: &Path,
    manifest: &Manifest,
) -> Result<BTreeSet<Uuid>, ServiceError> {
    /// The one member of a demographic record read here.
    #[derive(Deserialize)]
    struct Held {
        vo_id: VoId,
    }
    let mut parties = BTreeSet::new();
    for segment in &manifest.demographic_segments {
        let bytes = archive.read(segment)?;
        let held: Vec<Held> =
            serde_json::from_slice(&bytes).map_err(|e| archive_refusal(dir, segment, e))?;
        parties.extend(held.into_iter().map(|held| held.vo_id.0));
    }
    Ok(parties)
}

/// The parties of this repository's own `namespace` that a record names: in
/// the content of its versions, in their commit audits and in their
/// attestations.
pub(super) fn named_parties(
    namespace: &str,
    versions: &[VersionRecord],
    audits: &[AuditRow],
    attestations: &[AttestationRow],
) -> BTreeSet<Uuid> {
    let mut named = BTreeSet::new();
    let contents = versions
        .iter()
        .flat_map(|version| std::iter::once(&version.body).chain(&version.wrapped_original))
        .chain(
            audits
                .iter()
                .flat_map(|audit| std::iter::once(&audit.committer).chain(&audit.attestation)),
        )
        .chain(attestations.iter().map(|attestation| &attestation.data));
    for content in contents {
        gather(content, None, namespace, &mut named);
    }
    named
}

/// Adds the party of every `PARTY_REF` in `value`, which its parent holds
/// under `key`, to `named`.
fn gather(value: &Value, key: Option<&str>, namespace: &str, named: &mut BTreeSet<Uuid>) {
    match value {
        Value::Array(items) => {
            for item in items {
                gather(item, key, namespace, named);
            }
        }
        Value::Object(members) => {
            let text = |member: &str| members.get(member).and_then(Value::as_str);
            // NOTE: ITS-JSON lets a value of its attribute's declared class go without `_type`, and
            // these three attributes are declared PARTY_REF (RM common, demographic).
            let is_reference = text("_type").map_or(
                matches!(key, Some("external_ref" | "source" | "target")),
                |class| class == "PARTY_REF",
            );
            if is_reference
                && text("namespace") == Some(namespace)
                && let Some(id) = members.get("id").and_then(|id| id.get("value"))
                && let Some(party) = id.as_str().and_then(container)
            {
                named.insert(party);
            }
            for (member, held) in members {
                gather(held, Some(member), namespace, named);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

impl FerroEhrService {
    /// The report of the loaded record `id` of the class `kind`, when it
    /// names a party that neither `archived` nor this repository holds; its
    /// `dump_status` stays `true`, since the record is stored.
    ///
    /// # Errors
    /// A storage failure.
    pub(super) async fn missing_parties(
        &self,
        (kind, id): (&str, Uuid),
        named: &BTreeSet<Uuid>,
        archived: &BTreeSet<Uuid>,
    ) -> Result<Option<DumpLoadFailReport>, ServiceError> {
        let mut missing: BTreeSet<Uuid> = named.difference(archived).copied().collect();
        if missing.is_empty() {
            return Ok(None);
        }
        let asked: Vec<Uuid> = missing.iter().copied().collect();
        for held in
            dump_repo::read::demographic_containers_among(&self.demographic_pool, &asked).await?
        {
            missing.remove(&held);
        }
        Ok((!missing.is_empty()).then(|| DumpLoadFailReport {
            entity_type: kind.to_owned(),
            entity_id: id.to_string(),
            dump_status: true,
            error: Some(described(&missing)),
        }))
    }
}

/// What the report of a record says of the parties it misses.
fn described(missing: &BTreeSet<Uuid>) -> String {
    let named: Vec<String> = missing.iter().take(NAMED).map(Uuid::to_string).collect();
    let more = match missing.len().saturating_sub(NAMED) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "loaded, but it names parties that neither the archive nor this repository holds: {}{more}",
        named.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PARTY: &str = "1f00aa00-0000-4000-8000-000000000003";

    fn gathered(value: &Value) -> BTreeSet<Uuid> {
        let mut named = BTreeSet::new();
        gather(value, None, "demographic", &mut named);
        named
    }

    fn reference(namespace: &str, id: &str) -> Value {
        json!({ "namespace": namespace, "type": "PERSON", "id": { "value": id } })
    }

    #[test]
    fn a_reference_is_found_with_and_without_its_class() {
        let expected = BTreeSet::from([PARTY.parse().expect("a UUID")]);
        let mut typed = reference("demographic", PARTY);
        typed["_type"] = json!("PARTY_REF");
        assert_eq!(gathered(&json!({ "performer": [typed] })), expected);
        let untyped = json!({ "composer": { "external_ref": reference("demographic", PARTY) } });
        assert_eq!(gathered(&untyped), expected);
    }

    #[test]
    fn no_other_reference_names_a_party_of_this_repository() {
        let mut composition = reference("demographic", PARTY);
        composition["_type"] = json!("OBJECT_REF");
        for value in [
            json!({ "external_ref": reference("hospital-staff", PARTY) }),
            json!({ "external_ref": reference("demographic", "SYN-0001") }),
            json!({ "items": [reference("demographic", PARTY)] }),
            json!({ "target": composition }),
        ] {
            assert_eq!(gathered(&value), BTreeSet::new(), "{value}");
        }
    }

    #[test]
    fn a_report_names_five_parties_and_counts_the_rest() {
        let missing: BTreeSet<Uuid> = (0..7).map(Uuid::from_u128).collect();
        let said = described(&missing);
        assert!(said.ends_with(" and 2 more"), "{said}");
        assert_eq!(said.matches("00000000-").count(), 5, "{said}");
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The other half of the orphan sweep's comparison: the stored versions that name a
//! blob the store does not hold (#8703). It changes nothing. No openEHR spec governs
//! blob storage: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): multimedia offload over stored fragments \
              (family 8): the body is the canonical JSON the commit stored"
)]

use std::collections::BTreeSet;

use ferroehr_ext::multimedia::blob::{BlobKey, BlobStore};
use serde_json::Value;
use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use super::sweep::SweepError;
use crate::db::acquire::acquire;
use crate::ids::VoId;
use crate::storage::compact::version_uid;
use crate::storage::error::StorageError;
use crate::storage::stored_text::body_of;

/// How many URIs one read of the references takes.
const PAGE: i64 = 1000;

/// A stored version that names a blob the store does not hold.
///
/// It names a record, so it is for the operator's terminal and never for a log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingBlob {
    /// The EHR of the version; `None` for a party's.
    pub ehr_id: Option<Uuid>,
    /// The `OBJECT_VERSION_ID` of the version.
    pub version_uid: String,
    /// Where in the version the `DV_MULTIMEDIA` stands.
    pub path: String,
    /// The key the store does not hold.
    pub key: BlobKey,
}

/// What [`missing_in`] found in one domain.
#[derive(Debug, Default)]
pub(super) struct Found {
    /// The versions that name a blob the store does not hold.
    pub(super) missing: Vec<MissingBlob>,
    /// How many URIs name another bucket.
    pub(super) elsewhere: usize,
}

/// The versions of `pool`'s domain that name a blob of `store` which is not among
/// the `held` ones, in the order of their URIs.
///
/// A blob uploaded since the listing is asked for once more, so a commit beside the
/// comparison is not reported.
///
/// # Errors
/// [`SweepError`] when a read of the database or the store fails.
pub(super) async fn missing_in(
    store: &BlobStore,
    pool: &PgPool,
    held: &BTreeSet<BlobKey>,
) -> Result<Found, SweepError> {
    let mut found = Found::default();
    let mut after = String::new();
    loop {
        let uris: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT uri FROM blob_ref WHERE uri > $1 ORDER BY uri LIMIT $2",
        )
        .bind(&after)
        .bind(PAGE)
        .fetch_all(&mut *acquire(pool).await.map_err(StorageError::from)?)
        .await
        .map_err(StorageError::from)?;
        let Some(last) = uris.last() else {
            return Ok(found);
        };
        after.clone_from(last);
        for uri in &uris {
            // NOTE: a URI of another bucket names bytes this store never held.
            let Some(key) = store.key_from_uri(uri) else {
                found.elsewhere += 1;
                continue;
            };
            if !held.contains(&key) && !store.exists(&key).await? {
                found.missing.extend(naming(pool, uri, key).await?);
            }
        }
    }
}

/// The versions that name `uri`, one for each place it stands in.
async fn naming(pool: &PgPool, uri: &str, key: BlobKey) -> Result<Vec<MissingBlob>, StorageError> {
    let rows = sqlx::query(
        "SELECT v.ehr_id, v.vo_id, v.creating_system_id, v.trunk_version, v.branch_number, \
                v.branch_version, v.body \
         FROM blob_ref b JOIN version v ON v.tier = b.tier AND v.vo_id = b.vo_id \
             AND v.sys_version = b.sys_version \
         WHERE b.uri = $1 ORDER BY v.ehr_id, v.vo_id, v.sys_version",
    )
    .bind(uri)
    .fetch_all(&mut *acquire(pool).await?)
    .await?;
    let mut found = Vec::new();
    for row in &rows {
        let ehr_id: Option<Uuid> = row.try_get("ehr_id")?;
        let version_uid = version_uid(
            VoId(row.try_get("vo_id")?),
            row.try_get("creating_system_id")?,
            row.try_get("trunk_version")?,
            row.try_get("branch_number")?,
            row.try_get("branch_version")?,
        );
        let mut paths = Vec::new();
        if let Some(body) = body_of(row, "body")? {
            let body: Value = serde_json::from_str(&body).map_err(StorageError::body_decode)?;
            places(&body, uri, &mut String::new(), &mut paths);
        }
        found.extend(paths.into_iter().map(|path| MissingBlob {
            ehr_id,
            version_uid: version_uid.clone(),
            path,
            key,
        }));
    }
    Ok(found)
}

/// Adds to `paths` the path of each object under `value`, which stands at `at`, whose
/// `uri` is `uri`: the RM attributes, an element of a list by its archetype node id or
/// by its place, and no name or value of the record.
fn places(value: &Value, uri: &str, at: &mut String, paths: &mut Vec<String>) {
    let length = at.len();
    match value {
        Value::Object(members) => {
            if value.pointer("/uri/value").and_then(Value::as_str) == Some(uri) {
                paths.push(at.clone());
            }
            for (name, member) in members {
                at.push('/');
                at.push_str(name);
                places(member, uri, at, paths);
                at.truncate(length);
            }
        }
        Value::Array(elements) => {
            for (index, element) in elements.iter().enumerate() {
                let node = element.get("archetype_node_id").and_then(Value::as_str);
                at.push('[');
                match node {
                    Some(node) => at.push_str(node),
                    None => at.push_str(&index.to_string()),
                }
                at.push(']');
                places(element, uri, at, paths);
                at.truncate(length);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::places;

    #[test]
    fn a_place_is_named_by_its_attributes_and_node_ids() {
        let image = |uri: &str| json!({ "_type": "DV_MULTIMEDIA", "uri": { "value": uri } });
        let body = json!({
            "name": { "value": "Jane's scan" },
            "content": [{
                "archetype_node_id": "openEHR-EHR-OBSERVATION.scan.v1",
                "items": [
                    { "archetype_node_id": "at0002", "value": image("s3://b/one") },
                    { "archetype_node_id": "at0003", "value": image("s3://b/two") }
                ],
                "links": [image("s3://b/one")]
            }]
        });
        let mut paths = Vec::new();
        places(&body, "s3://b/one", &mut String::new(), &mut paths);
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                "/content[openEHR-EHR-OBSERVATION.scan.v1]/items[at0002]/value",
                "/content[openEHR-EHR-OBSERVATION.scan.v1]/links[0]",
            ]
        );
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which stored versions of an object an Extract counts, and which it carries
//! when it asks for the latest one.
//!
//! The latest version is the one added last, on the trunk or a branch (RM
//! common `VERSIONED_OBJECT.latest_version`). A branch version "cannot be copied
//! without \[its\] corresponding preceding versions on the same branch (if any)
//! and trunk versions also being copied" (RM common master06 §Copying), so the
//! versions before it on its branch and the trunk version it starts from go with
//! it.

use openehr_base::v1_3::base_types::identification::lexical::composite_ids_equal;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::storage::access_facts::refused_of_object;
use crate::storage::extract_repo::{StoredPlace, version_places};

/// The stored versions of `vo_id`, an object of `ehr_id`, the requestor may read,
/// in their order.
///
/// # Errors
/// [`ServiceError`] when the store does not answer.
pub(super) async fn readable_versions(
    pool: &sqlx::PgPool,
    ehr_id: EhrId,
    vo_id: VoId,
) -> Result<Vec<StoredPlace>, ServiceError> {
    let mut versions = version_places(pool, vo_id).await?;
    // NOTE: Regulation (EU) 2025/327 Art. 8 goes before RM ehr_extract 5.3.2, so an
    // extract counts the versions its requestor may read.
    let refused = refused_of_object(pool, ehr_id, vo_id, versions.len()).await?;
    versions.retain(|version| !refused.at(vo_id, version.sys_version));
    Ok(versions)
}

/// The ordinals of the latest version of the object `versions` are all of, and
/// of what a copy of it carries with it, in their order.
pub(super) fn latest_with_its_line(versions: &[StoredPlace]) -> Vec<i32> {
    let Some(latest) = versions.iter().find(|version| version.is_latest) else {
        return Vec::new();
    };
    versions
        .iter()
        .filter(|version| version.is_latest || comes_with(version, latest))
        .map(|version| version.sys_version)
        .collect()
}

/// Whether a copy of `latest`, on a branch, needs `version`: the trunk version
/// the branch starts from, or an earlier one of the branch. The versions made
/// here are one line whatever id this system had (master06 §Moving Version
/// Containers).
fn comes_with(version: &StoredPlace, latest: &StoredPlace) -> bool {
    let (fork, branch, at) = latest.tree.columns();
    let (trunk, number, earlier) = version.tree.columns();
    if branch == 0 || trunk != fork {
        return false;
    }
    number == 0
        || (number == branch
            && earlier < at
            && (composite_ids_equal(&version.system, &latest.system)
                || !(version.imported || latest.imported)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::versioning::object_version_id::TreeId;

    fn stored(sys_version: i32, tree: TreeId, system: &str) -> StoredPlace {
        StoredPlace {
            sys_version,
            tree,
            system: system.to_owned(),
            imported: system != "here",
            is_latest: false,
        }
    }

    #[test]
    fn the_latest_of_the_trunk_goes_alone() {
        let mut versions = vec![
            stored(1, TreeId::trunk(1), "here"),
            stored(2, TreeId::branch(1, 1, 1), "there"),
            stored(3, TreeId::trunk(2), "here"),
        ];
        assert_eq!(latest_with_its_line(&versions), Vec::<i32>::new());
        versions[2].is_latest = true;
        assert_eq!(latest_with_its_line(&versions), [3]);
    }

    #[test]
    fn a_branch_version_takes_its_branch_and_its_fork_with_it() {
        let mut versions = vec![
            stored(1, TreeId::trunk(1), "there"),
            stored(2, TreeId::trunk(2), "there"),
            stored(3, TreeId::branch(1, 1, 1), "here"),
            stored(4, TreeId::branch(2, 1, 1), "elsewhere"),
            stored(5, TreeId::branch(2, 1, 1), "here"),
            stored(6, TreeId::branch(2, 2, 1), "here"),
            stored(7, TreeId::branch(2, 1, 2), "here"),
        ];
        versions[6].is_latest = true;
        assert_eq!(latest_with_its_line(&versions), [2, 5, 7]);
    }
}

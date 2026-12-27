// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The value sets of the in-process openEHR terminology, the
//! compile-time-embedded `openehr-term` bundle (TERM 3.1.0).
//!
//! BASE `docs/architecture_overview/master12-terminology.adoc` grounds the
//! `openehr` id and the split into groups and code sets. A value set is an
//! internal group by its `openehr_id` or its display name, or an internal code
//! set by its `openehr_id`. openEHR codes are scoped to their group (SPECPR-51),
//! so a code is only ever asked for within a value set. The vocabularies are
//! flat, so no code strictly subsumes another.

use std::collections::BTreeSet;

use openehr_term::bundle::openehr;

use crate::error::ServiceError;
use crate::error::refusal::Missing;
use crate::versioning::audit::OPENEHR;

/// The codes of the value set `value_set`, `None` when the bundle holds none
/// of that id or name.
fn members(value_set: &str) -> Option<Vec<&'static str>> {
    let terminology = openehr();
    let group = terminology.group(value_set).or_else(|| {
        terminology
            .group_id(value_set)
            .and_then(|id| terminology.group(id))
    });
    if let Some(group) = group {
        let concepts = group.concepts.iter().flatten();
        return Some(concepts.map(|concept| concept.id.as_str()).collect());
    }
    let codes = terminology.code_set(value_set)?.codes.iter().flatten();
    Some(codes.map(|code| code.value.as_str()).collect())
}

/// The codes of the value set `value_set`, each once and in order.
///
/// # Errors
/// [`ServiceError::NotFound`] when the bundle does not hold it.
pub(super) fn get_value_set(value_set: &str) -> Result<Vec<String>, ServiceError> {
    let codes = members(value_set).ok_or_else(|| {
        ServiceError::not_found(
            Missing::VersionedObject,
            format!("value set `{value_set}` in terminology `{OPENEHR}`"),
        )
    })?;
    let codes: BTreeSet<&str> = codes.into_iter().collect();
    Ok(codes.into_iter().map(str::to_owned).collect())
}

/// Whether the value set `value_set` holds `code`; one the bundle does not
/// hold has no member.
pub(crate) fn value_set_validate(value_set: &str, code: &str) -> bool {
    members(value_set).is_some_and(|codes| codes.contains(&code))
}

/// Whether one code strictly subsumes another in `terminology_id`, the
/// `openehr` terminology or one of its external code sets: never, since each
/// is flat and strict subsumption excludes the code itself.
///
/// # Errors
/// [`ServiceError::NotFound`] when the bundle does not know `terminology_id`.
pub(super) fn subsumes(terminology_id: &str) -> Result<bool, ServiceError> {
    let external = |id: &str| {
        openehr()
            .external_code_sets()
            .iter()
            .any(|set| set.external_id.as_deref() == Some(id) || set.openehr_id == id)
    };
    if terminology_id == OPENEHR || external(terminology_id) {
        Ok(false)
    } else {
        Err(ServiceError::not_found(
            Missing::VersionedObject,
            format!("terminology `{terminology_id}`"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subsumes_is_strict_so_flat_vocabularies_never_subsume() {
        assert!(!subsumes("openehr").expect("the openEHR terminology"));
        assert!(!subsumes("ISO_639-1").expect("an external code set"));
        assert!(matches!(
            subsumes("bogus"),
            Err(ServiceError::NotFound(r)) if r.kind == Missing::VersionedObject
        ));
    }

    #[test]
    fn value_set_group_membership() {
        // 249 is `creation` in the audit_change_type group.
        assert!(value_set_validate("audit_change_type", "249"));
        assert!(!value_set_validate("audit_change_type", "99999"));
        let codes = get_value_set("audit_change_type").expect("value set");
        assert!(codes.iter().any(|code| code == "249"));

        assert!(matches!(
            get_value_set("no_such_group"),
            Err(ServiceError::NotFound(r)) if r.kind == Missing::VersionedObject
        ));
        assert!(!value_set_validate("no_such_group", "249"));
    }

    #[test]
    fn value_set_by_display_name() {
        assert!(value_set_validate("audit change type", "249"));
    }
}

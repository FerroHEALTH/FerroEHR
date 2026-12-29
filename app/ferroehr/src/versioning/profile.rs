// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `spec_profile` compatibility stamp and the read-time refusal it feeds.
//!
//! No openEHR spec governs runtime specification-generation selection — our own
//! design/extension. The compatibility direction it rests on is spec-governed:
//! the openEHR release strategy
//! (<https://specifications.openehr.org/governance/release_strategy>) defines a
//! minor release as "significant additions that do not change the semantics of
//! the existing part of the release", so a body accepted by a released
//! generation stays acceptable to a later development generation and never the
//! reverse. RM 1.2.0 breaks that once ([`crate::versioning::released`]).
//!
//! Every commit therefore asks whether the released generation could read its
//! body ([`stamp`]). The `development` profile stores the answer
//! (`version.stable_compatible`); the `stable` profile refuses the write when
//! the answer is no. A read under `stable` refuses a version that answer marks
//! inexpressible, rather than serving a body it does not implement or rewriting
//! one it must not.

use openehr_rm::prelude::{Agent, Folder, Group, History, Organisation, Person};
use openehr_rm::v1_2::access::RmObject;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use serde_json::Value;

use crate::config::profile::SpecProfile;
use crate::error::{ServiceError, Violation};
use crate::versioning::Kind;
use crate::versioning::body::Body;
use crate::versioning::released::ReleasedComposition;

/// Reads `canonical` with the RELEASED (`stable` profile) generation's strict
/// reader, returning its refusal.
///
/// A draft may lack mandatory values (RM common master06 §Incomplete Content),
/// which that reader refuses of either generation, so a refused body is read
/// again with a stand-in for each value the released classes demand: what it
/// states alone decides.
pub(crate) fn read_as_released(
    kind: Kind,
    canonical: &Value,
) -> Result<(), openehr_its::json::JsonParseError> {
    use openehr_rm::v1_1::validate::incomplete::completed;
    read_strictly(kind, canonical)
        .or_else(|_| read_strictly(kind, &completed(kind.as_str(), canonical)))
}

/// [`read_as_released`] of a body that has to hold every mandatory value.
fn read_strictly(kind: Kind, canonical: &Value) -> Result<(), openehr_its::json::JsonParseError> {
    /// Reads the value as `T` and discards it — only the refusal matters here.
    fn probe<T: serde::de::DeserializeOwned>(
        value: &Value,
    ) -> Result<(), openehr_its::json::JsonParseError> {
        openehr_its::json::from_canonical_value::<T>(value).map(drop)
    }
    match kind {
        Kind::Composition => probe::<ReleasedComposition>(canonical),
        Kind::EhrStatus => probe::<openehr_rm::v1_1::ehr::ehr_status::EhrStatus>(canonical),
        Kind::EhrAccess => probe::<openehr_rm::v1_1::ehr::ehr_access::EhrAccess>(canonical),
        Kind::Folder => probe::<openehr_rm::v1_1::common::directory::folder::Folder>(canonical),
        Kind::Agent => probe::<openehr_rm::v1_1::demographic::agent::Agent>(canonical),
        Kind::Group => probe::<openehr_rm::v1_1::demographic::group::Group>(canonical),
        Kind::Organisation => {
            probe::<openehr_rm::v1_1::demographic::organisation::Organisation>(canonical)
        }
        Kind::Person => probe::<openehr_rm::v1_1::demographic::person::Person>(canonical),
        Kind::Role => probe::<openehr_rm::v1_1::demographic::role::Role>(canonical),
        Kind::PartyRelationship => {
            probe::<openehr_rm::v1_1::demographic::party_relationship::PartyRelationship>(canonical)
        }
    }
}

/// The value a commit of `body` stores in `version.stable_compatible`: whether
/// the RELEASED generation set can express it.
///
/// Every version written here passes this function, whichever door it came by,
/// so this is where the `stable` profile refuses what its generations do not
/// define. A typed body is asked over its typed value and is read by the
/// released reader only for the text of a refusal.
///
/// # Errors
/// Under `stable`, the refusal of [`refuse_write`].
pub(crate) fn stamp(profile: SpecProfile, kind: Kind, body: &Body) -> Result<bool, ServiceError> {
    let expressible = match body.canonical() {
        Some(canonical) => canonical.is_null() || read_as_released(kind, canonical).is_ok(),
        None => body.expressible_in_released().unwrap_or(false),
    };
    if expressible || profile != SpecProfile::Stable {
        return Ok(expressible);
    }
    read_as_released(kind, &body.clone().into_canonical())
        .map(|()| true)
        .map_err(|refusal| refuse_write(profile, kind, refusal))
}

/// Refuses a write whose content the active profile's generations do not
/// define, naming what it is and where it stands.
///
/// NOTE: ITS-REST `responses/422.yaml`, the content "could be converted to a resource, but there are
/// semantic validation errors". No openEHR spec governs runtime generation selection: our own design.
fn refuse_write(
    profile: SpecProfile,
    kind: Kind,
    refusal: openehr_its::json::JsonParseError,
) -> ServiceError {
    ServiceError::content_invalid(
        Violation::new(format!(
            "the {kind} holds what the active spec_profile `{profile}` (RM {generation}) does not \
             define: {refusal}",
            kind = kind.as_str(),
            generation = profile.rm().spec_version(),
        ))
        .with_decode_failure(&refusal)
        .with_source(refusal),
    )
}

/// Refuses under `stable` a body holding an empty list the released
/// generation's reader refuses: the shared reader takes `[]` where RM 1.2.0
/// gives the list no invariant, and writes no empty list, so nothing later
/// shows that one was sent.
///
/// # Errors
/// The `400` of a body the RM 1.1.0 ITS-JSON schemas refuse (`minItems: 1`),
/// naming the list.
pub(crate) fn refuse_empty_lists(profile: SpecProfile, body: &Body) -> Result<(), ServiceError> {
    if profile != SpecProfile::Stable {
        return Ok(());
    }
    match body.as_rm().and_then(empty_list) {
        Some(list) => Err(ServiceError::precondition(format!(
            "invalid canonical JSON body: `{list}` has to hold at least one element (ITS-JSON of \
             RM 1.1.0, minItems 1)"
        ))),
        None => Ok(()),
    }
}

/// The first list at or below `rm` that is stated empty and that ITS-JSON gives
/// `minItems: 1` where RM 1.2.0 states no bound.
fn empty_list(rm: &dyn RmObject) -> Option<&'static str> {
    fn stated<T>(list: Option<&Vec<T>>) -> bool {
        list.is_some_and(Vec::is_empty)
    }
    let any = rm.as_any();
    let languages = [
        any.downcast_ref::<Agent>().map(|a| a.languages.as_ref()),
        any.downcast_ref::<Group>().map(|a| a.languages.as_ref()),
        any.downcast_ref::<Organisation>()
            .map(|a| a.languages.as_ref()),
        any.downcast_ref::<Person>().map(|a| a.languages.as_ref()),
    ];
    if languages.into_iter().flatten().any(stated) {
        return Some("languages");
    }
    if any
        .downcast_ref::<Folder>()
        .is_some_and(|folder| stated(folder.folders.as_ref()))
    {
        return Some("folders");
    }
    if any
        .downcast_ref::<History<ItemStructure>>()
        .is_some_and(|history| stated(history.events.as_ref()))
    {
        return Some("events");
    }
    rm.children().find_map(|(_, _, child)| empty_list(child))
}

/// Refuses to serve a stored version the active profile's generations cannot
/// express.
///
/// The refusal is the generic `conflict` status, `409`, taking the same
/// bridge row every other `409` takes. No openEHR spec governs runtime
/// generation selection, so the status comes from HTTP itself: RFC 9110
/// §15.5.10 assigns `409` to "a conflict with the current state of the target
/// resource" whose resolution the response should describe, which is this case,
/// the stored state conflicting with the declared profile.
fn refuse(
    profile: SpecProfile,
    kind: Kind,
    version_uid: &str,
    refusal: &openehr_its::json::JsonParseError,
) -> ServiceError {
    // NOTE (reliability.md §PHI caveat): the reader diagnostic can quote stored
    // content, so it is traced and never put on the wire; the wire message
    // carries identifiers, the profile and the remedy.
    tracing::warn!(
        spec_profile = profile.as_str(),
        kind = kind.as_str(),
        version_uid,
        error = %refusal,
        "refusing to serve a stored version the active spec_profile cannot express"
    );
    ServiceError::conflict(format!(
        "version {version_uid} ({kind}) was stored using openEHR specification surface the \
             active spec_profile `{profile}` does not define, and this server never \
             down-converts stored content; set spec_profile = \"development\" to read it",
        kind = kind.as_str(),
    ))
}

/// The read-time profile gate: refuses a stored version body the ACTIVE profile
/// cannot express, and passes everything else through untouched.
///
/// `stamp` is the stored `version.stable_compatible`, `None` for a row a
/// verbatim-replay path wrote (the EHR-Extract import and the archive load),
/// which is assessed on the fly without writing the answer back.
///
/// # Errors
/// A `409`-class [`ServiceError::Conflict`] naming the profile, the version and
/// the remedy — see [`refuse`].
pub(crate) fn gate(
    profile: SpecProfile,
    kind: Kind,
    stamp: Option<bool>,
    canonical: &Value,
    version_uid: &dyn Fn() -> String,
) -> Result<(), ServiceError> {
    if profile != SpecProfile::Stable || canonical.is_null() {
        return Ok(());
    }
    match stamp {
        Some(true) => Ok(()),
        // The stamp says the released generations cannot express this body; the
        // reader is run again only to produce the traced diagnostic, on a
        // refusal path that ends the request anyway.
        Some(false) | None => match read_as_released(kind, canonical) {
            Ok(()) => Ok(()),
            Err(e) => Err(refuse(profile, kind, &version_uid(), &e)),
        },
    }
}

/// The AQL result-assembly profile gate: refuses the query when a whole-object
/// (or subtree) `RESULT_SET` cell would serve content out of a stored version
/// the ACTIVE profile's generations cannot express.
///
/// A whole-object projection serves a stored version body, so it answers the
/// same question [`gate`] answers on the resource reads, keyed on the same
/// per-version stamp. The refusal is the whole query: the ITS-REST `RESULT_SET`
/// is columns and rows of values with no per-row diagnostic channel
/// (`responses/200_Query.yaml`), so the
/// only per-row alternative would be a silent elision.
///
/// Scalar and leaf cells are not gated: they serve data values over paths the
/// planning gate already bounded to the active generation's declared surface
/// (`crate::aql::analyze`).
///
/// # Errors
/// The `409`-class [`ServiceError::Conflict`] of [`refuse`], naming the first
/// offending version in `(vo_id, sys_version)` order; a storage failure of the
/// candidate read or the body load; and an exception naming a candidate whose
/// root or body the reads did not find, which is never served unassessed.
pub(crate) async fn gate_result_bodies(
    pool: &sqlx::PgPool,
    profile: SpecProfile,
    anchors: &[crate::storage::node_repo::SubtreeAnchor],
) -> Result<(), ServiceError> {
    if profile != SpecProfile::Stable || anchors.is_empty() {
        return Ok(());
    }
    let versions: Vec<(crate::ids::VoId, i32)> = anchors
        .iter()
        .map(|a| (a.vo_id, a.sys_version))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let candidates =
        crate::storage::version_repo::read::read_profile_gate_candidates(pool, &versions).await?;
    if candidates.is_empty() {
        return Ok(());
    }
    // The stamp is a per-VERSION fact, so the assessment reads the whole stored
    // body — the projected subtree is a fragment of it and answers a narrower
    // question than the stamp records.
    let roots: Vec<crate::storage::node_repo::SubtreeAnchor> = candidates
        .iter()
        .filter_map(|c| {
            c.root_interval
                .map(|(num, num_cap)| crate::storage::node_repo::SubtreeAnchor {
                    vo_id: c.vo_id,
                    sys_version: c.sys_version,
                    num,
                    num_cap,
                })
        })
        .collect();
    let bodies = crate::storage::node_repo::read_subtrees_canonical(pool, &roots).await?;
    for candidate in &candidates {
        let kind = Kind::from_type(&candidate.kind).ok_or_else(|| {
            ServiceError::exception(format!(
                "version.kind {:?} of versioned object {} is not an RM versioned type",
                candidate.kind, candidate.vo_id
            ))
        })?;
        let version_uid = || {
            crate::versioning::object_version_id::object_version_id(
                candidate.vo_id,
                &candidate.creating_system_id,
                crate::versioning::object_version_id::TreeId::from_columns(
                    candidate.trunk_version,
                    candidate.branch_number,
                    candidate.branch_version,
                ),
            )
        };
        // A candidate came from a result row, so it has node rows: a root or
        // body the reads did not find is a storage defect, refused (#4960).
        let canonical = candidate
            .root_interval
            .and_then(|(num, num_cap)| {
                bodies.get(&crate::storage::node_repo::SubtreeAnchor {
                    vo_id: candidate.vo_id,
                    sys_version: candidate.sys_version,
                    num,
                    num_cap,
                })
            })
            .filter(|body| !body.is_null())
            .ok_or_else(|| {
                ServiceError::exception(format!(
                    "the stored body of version {} could not be read for the spec_profile \
                     `{profile}` assessment, so it is not served",
                    version_uid()
                ))
            })?;
        gate(
            profile,
            kind,
            candidate.stable_compatible,
            canonical,
            &version_uid,
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[expect(
    clippy::panic_in_result_fn,
    reason = "Result-returning tests with assertions — the Book ch11 shape \
              (https://doc.rust-lang.org/book/ch11-01-writing-tests.html)"
)]
mod tests {
    use super::*;

    /// The stamp a commit of the canonical `body` stores under `development`.
    fn stable_compatible(body: &Value) -> bool {
        stamp(
            SpecProfile::Development,
            Kind::Composition,
            &Body::Canonical(body.clone()),
        )
        .expect("the development profile refuses nothing")
    }

    /// A COMPOSITION carrying the given `content` list.
    fn composition(content: &Value) -> Value {
        serde_json::json!({
            "_type": "COMPOSITION",
            "name": { "_type": "DV_TEXT", "value": "generic" },
            "archetype_node_id": "openEHR-EHR-COMPOSITION.encounter.v1",
            "language": { "_type": "CODE_PHRASE",
                          "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
                          "code_string": "en" },
            "territory": { "_type": "CODE_PHRASE",
                           "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_3166-1" },
                           "code_string": "NL" },
            "category": { "_type": "DV_CODED_TEXT", "value": "event",
                          "defining_code": { "_type": "CODE_PHRASE",
                                             "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                                             "code_string": "433" } },
            "composer": { "_type": "PARTY_IDENTIFIED", "name": "Dr Test" },
            "content": content
        })
    }

    /// A COMPOSITION whose one `content` item is a `GENERIC_ENTRY` whose `data`
    /// is a `CLUSTER` — surface only the DEVELOPMENT generation defines.
    ///
    /// `GENERIC_ENTRY.data` is typed `ITEM_TREE` in RM 1.1.0 and RETYPED to the
    /// abstract `ITEM` (= `CLUSTER` | `ELEMENT`) after that release: SPECRM-18,
    /// "Change `GENERIC_ENTRY` data attribute type from `ITEM_TREE` to the
    /// abstract `ITEM` class" (`RM/docs/integration/master00-amendment_record.adoc`,
    /// issue 1.0, above the `RM Release 1.1.0` marker). The two types are
    /// disjoint, so a `CLUSTER` here is readable by the development generation
    /// and refused by the released one.
    fn development_only_composition() -> Value {
        composition(&serde_json::json!([ {
            "_type": "GENERIC_ENTRY",
            "name": { "_type": "DV_TEXT", "value": "entry" },
            "archetype_node_id": "openEHR-EHR-GENERIC_ENTRY.msg.v1",
            "data": {
                "_type": "CLUSTER",
                "name": { "_type": "DV_TEXT", "value": "data" },
                "archetype_node_id": "at0000",
                "items": [ {
                    "_type": "ELEMENT",
                    "name": { "_type": "DV_TEXT", "value": "leaf" },
                    "archetype_node_id": "at0001",
                    "value": { "_type": "DV_TEXT", "value": "x" }
                } ]
            }
        } ]))
    }

    /// A COMPOSITION whose one `content` item is an ordinary `SECTION` — a body
    /// both generation sets express.
    fn stable_clean_composition() -> Value {
        composition(&serde_json::json!([ {
            "_type": "SECTION",
            "name": { "_type": "DV_TEXT", "value": "section" },
            "archetype_node_id": "openEHR-EHR-SECTION.adhoc.v1"
        } ]))
    }

    /// `FOLDER.folders` and `HISTORY.events` are lists of `0..*` in RM 1.2.0,
    /// which the ITS-JSON schemas of RM 1.1.0 want filled: `stable` refuses an
    /// empty one at any depth, and `development` takes it.
    #[test]
    fn an_empty_list_is_refused_under_the_stable_profile_alone() {
        let folder = |folders: Value| {
            serde_json::json!({
                "_type": "FOLDER", "archetype_node_id": "at0001",
                "name": { "_type": "DV_TEXT", "value": "folder" }, "folders": folders
            })
        };
        let read = |value: &Value| {
            Body::from(
                openehr_its::json::from_canonical_value::<Folder>(value)
                    .expect("RM 1.2.0 admits the folder"),
            )
        };
        let mut plain = folder(Value::Null);
        plain.as_object_mut().expect("an object").remove("folders");
        let empty = folder(serde_json::json!([]));
        let nested = folder(serde_json::json!([empty]));
        for refused in [&empty, &nested] {
            let body = read(refused);
            assert!(refuse_empty_lists(SpecProfile::Stable, &body).is_err());
            assert!(refuse_empty_lists(SpecProfile::Development, &body).is_ok());
        }
        let filled = folder(serde_json::json!([plain]));
        assert!(refuse_empty_lists(SpecProfile::Stable, &read(&filled)).is_ok());
    }

    /// A body both generations express stamps `true`.
    #[test]
    fn a_released_generation_body_is_stable_compatible() {
        let body = stable_clean_composition();
        if let Err(e) = read_as_released(Kind::Composition, &body) {
            panic!("the released reader must accept the SECTION body: {e}");
        }
        assert!(stable_compatible(&body));
    }

    /// A body only the development generation expresses stamps `false`.
    #[test]
    fn a_development_only_body_is_not_stable_compatible() {
        let body = development_only_composition();
        if let Err(e) =
            openehr_its::json::from_canonical_value::<openehr_rm::prelude::Composition>(&body)
        {
            panic!("the development reader must accept the CLUSTER body: {e}");
        }
        assert!(!stable_compatible(&body));
    }

    /// The `stable` profile refuses a write its generations do not define, in
    /// either form a commit carries it, and says what that is; what they define
    /// it stamps `true`.
    #[test]
    fn stable_profile_refuses_the_write_of_a_development_only_body() -> Result<(), ServiceError> {
        let typed = |body: &Value| {
            crate::versioning::body::decode_member(
                Kind::Composition,
                body,
                false,
                SpecProfile::Development,
            )
            .map(|read| read.expect("a complete body has a typed form"))
        };
        let (clean, later) = (stable_clean_composition(), development_only_composition());
        for body in [Body::Canonical(clean.clone()), typed(&clean)?] {
            assert!(stamp(SpecProfile::Stable, Kind::Composition, &body)?);
        }
        for body in [Body::Canonical(later.clone()), typed(&later)?] {
            let refused = stamp(SpecProfile::Stable, Kind::Composition, &body);
            let Err(ServiceError::Unprocessable { violation, .. }) = refused else {
                panic!("expected the 422-class refusal, got {refused:?}");
            };
            let said = violation.to_string();
            for named in ["`stable`", "RM 1.1.0", "data"] {
                assert!(said.contains(named), "{named}: {said}");
            }
        }
        Ok(())
    }

    /// RM common master06 §Incomplete Content: a draft that lacks a value uses
    /// nothing of another release, and one that lacks a value and holds a class
    /// or an attribute the released RM does not define does.
    #[test]
    fn a_draft_is_judged_on_what_it_states() -> Result<(), ServiceError> {
        let lacking = |mut body: Value| {
            let members = body.as_object_mut().expect("an object");
            members.remove("composer");
            members.remove("category");
            body
        };
        let kind = Kind::Composition;
        let clean = lacking(stable_clean_composition());
        assert!(stable_compatible(&clean));
        let mut attribute = clean.clone();
        attribute["not_of_the_rm"] = serde_json::json!(true);
        let class = lacking(development_only_composition());
        let mut both = class.clone();
        both["content"][0]["data"]["name"] = Value::Null;
        for refused in [&attribute, &class, &both] {
            assert!(!stable_compatible(refused));
        }
        for stamp in [Some(false), None] {
            let uid = || "uid".to_owned();
            gate(SpecProfile::Stable, kind, stamp, &clean, &uid)?;
            for refused in [&attribute, &class, &both] {
                assert!(gate(SpecProfile::Stable, kind, stamp, refused, &uid).is_err());
            }
        }
        Ok(())
    }

    /// A logically deleted version (no node rows → `Value::Null`) carries
    /// nothing a generation could fail to express (RM common master06 §Logical
    /// Deletion).
    #[test]
    fn a_deleted_version_is_stable_compatible_and_never_gated() -> Result<(), ServiceError> {
        assert!(stable_compatible(&Value::Null));
        gate(
            SpecProfile::Stable,
            Kind::Composition,
            Some(false),
            &Value::Null,
            &|| "uid".to_owned(),
        )
    }

    /// The gate is a no-op under the development profile, whatever the stamp
    /// says — the development generations express the released surface too.
    #[test]
    fn development_profile_serves_every_stamp() -> Result<(), ServiceError> {
        let body = development_only_composition();
        for stamp in [Some(true), Some(false), None] {
            gate(
                SpecProfile::Development,
                Kind::Composition,
                stamp,
                &body,
                &|| "uid".to_owned(),
            )?;
        }
        Ok(())
    }

    /// Under the `stable` profile a `false` stamp refuses with the `409`-class
    /// conflict naming the profile, the version and the remedy.
    #[test]
    fn stable_profile_refuses_a_false_stamp() {
        let err = gate(
            SpecProfile::Stable,
            Kind::Composition,
            Some(false),
            &development_only_composition(),
            &|| "1e2::sys::1".to_owned(),
        )
        .expect_err("a development-only body is refused under the stable profile");
        let ServiceError::Conflict(err) = &err else {
            panic!("expected the 409-class conflict, got {err:?}");
        };
        assert_eq!(err.kind, crate::error::refusal::Clash::State);
        assert!(err.message.contains("1e2::sys::1"), "{}", err.message);
        assert!(err.message.contains("stable"), "{}", err.message);
        assert!(err.message.contains("development"), "{}", err.message);
    }

    /// An unstamped (`NULL`) row is assessed on the fly, in both directions.
    #[test]
    fn a_null_stamp_is_assessed_on_the_fly() -> Result<(), ServiceError> {
        gate(
            SpecProfile::Stable,
            Kind::Composition,
            None,
            &stable_clean_composition(),
            &|| "uid".to_owned(),
        )?;
        assert!(
            gate(
                SpecProfile::Stable,
                Kind::Composition,
                None,
                &development_only_composition(),
                &|| "uid".to_owned(),
            )
            .is_err(),
            "an unstamped development-only body is refused under the stable profile"
        );
        Ok(())
    }

    /// A `true` stamp that the released reader would in fact refuse is still
    /// served: the stamp is the authority on the fast path, which is what
    /// makes it worth storing.
    #[test]
    fn a_true_stamp_is_trusted_without_reparsing() -> Result<(), ServiceError> {
        gate(
            SpecProfile::Stable,
            Kind::Composition,
            Some(true),
            &development_only_composition(),
            &|| "uid".to_owned(),
        )
    }
}

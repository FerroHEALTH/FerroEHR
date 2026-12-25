// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parameters several EHR-group operations take: one many of them take as
//! a type an operation's `params(...)` names, one a pair of them takes as the
//! description both give it.

use utoipa::PartialSchema as _;
use utoipa::openapi::Required;
use utoipa::openapi::path::{Parameter, ParameterBuilder, ParameterIn};

/// The `ehr_id` path segment.
pub(super) struct EhrId;

impl utoipa::IntoParams for EhrId {
    fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
        vec![
            ParameterBuilder::new()
                .name("ehr_id")
                .parameter_in(ParameterIn::Path)
                .description(Some(
                    "EHR identifier, taken from EHR.ehr_id.value — a UUID (`Resources.md` \
                     §\"Identifier types\").",
                ))
                .required(Required::True)
                .schema(Some(String::schema()))
                .example(Some("7d44b88c-4199-4bad-97dc-d78268e01398".into()))
                .build(),
        ]
    }
}

/// The `expand_multimedia` query parameter of a read.
pub(super) struct ExpandMultimedia;

impl utoipa::IntoParams for ExpandMultimedia {
    fn into_params(_: impl Fn() -> Option<ParameterIn>) -> Vec<Parameter> {
        vec![
            ParameterBuilder::new()
                .name("expand_multimedia")
                .parameter_in(ParameterIn::Query)
                .description(Some(
                    "OUR OWN EXTENSION — no openEHR spec governs this parameter. `true` \
                     transparently re-inlines DV_MULTIMEDIA content this deployment \
                     externalized to object storage, verifying its integrity, so the \
                     served body carries the original data again (the offload-added uri \
                     and integrity fields remain alongside it). A no-op when the body \
                     holds no external media; an error when the content cannot be \
                     restored, never a silent fall back to the stored reference.",
                ))
                .required(Required::False)
                .schema(Some(bool::schema()))
                .example(Some(true.into()))
                .build(),
        ]
    }
}

/// Describes `openehr-version` on the creation of an `EHR`.
pub(super) const EHR_CREATION_VERSION: &str = "\
    Committal metadata for the EHR_STATUS VERSION the creation commits, as an \
    attribute-path list — e.g. `lifecycle_state.code_string=\"532\"`. Merged \
    with the server defaults. A `lifecycle_state` of `523|deleted|` is REFUSED \
    here (`422`): logical deletion removes the version's data and sets that \
    state in one act (RM common master06 §\"Logical Deletion\"), so a commit \
    that carries content cannot claim it.";

/// Describes `openehr-audit-details` on the creation of an `EHR`.
pub(super) const EHR_CREATION_AUDIT: &str = "\
    Committal AUDIT_DETAILS for the creating CONTRIBUTION, as an \
    attribute-path list; the header MAY repeat — e.g. `description.value=\"EHR \
    opened at triage\"`, `committer.name=\"John \
    Doe\",committer.external_ref.id=\"BC8132EA-8F4A-11E7-BB31-BE2E44B06B34\",committer.external_ref.namespace=\"demographic\",committer.external_ref.type=\"PERSON\"`, \
    `system_id=\"example.openehr.systemid\"`. `change_type` is constrained to \
    `249|creation|` (a create commits a first version); `time_committed` is \
    always server-set, and an omitted `system_id` defaults to the server's \
    configured identifier.";

/// Describes the `version_uid` of an `EHR_STATUS` read.
pub(super) const EHR_STATUS_VERSION_UID: &str = "\
    VERSION identifier, taken from VERSION.uid.value — an OBJECT_VERSION_ID \
    `{object_id}::{creating_system_id}::{version_tree_id}` (`Resources.md` \
    §\"Identifier types\"). The addressed uid must name the served version's \
    full three-part identity; a fabricated `creating_system_id` names no \
    VERSION here and is `404`.";

/// Describes the `version_at_time` of a read from a version container.
pub(super) const VERSION_AT_TIME: &str = "\
    A time in the extended ISO 8601 format; the VERSION extant at that time is \
    returned. Absent means the latest VERSION. The timezone is optional — \
    server-local when omitted (`Resources.md` §\"Datetime format\": query \
    parameters \"MUST always use the _extended_ ISO 8601 format\" and \
    \"Timezone SHOULD be only supplied when needed, otherwise the local \
    timezone is assumed\").";

/// Describes `openehr-item-tag` on a `COMPOSITION` commit.
pub(super) const COMPOSITION_ITEM_TAG: &str = "\
    Item tags to set on the VERSIONED_COMPOSITION (VERSIONED_OBJECT-level \
    target); an empty value removes all (`Requests_and_responses.md` \
    §\"openehr-item-tag and openehr-version-item-tag\", \"Usage in \
    Requests\"). MAY be echoed back in the response header of the same name.";

/// Describes `openehr-version-item-tag` on a `COMPOSITION` commit.
pub(super) const COMPOSITION_VERSION_ITEM_TAG: &str = "\
    Item tags to set on the new COMPOSITION VERSION; an empty value removes \
    all (same section, \"Usage in Requests\"). MAY be echoed back in the \
    response header of the same name.";

/// Describes the `versioned_object_uid` of a `VERSIONED_COMPOSITION`.
pub(super) const VERSIONED_COMPOSITION_UID: &str = "\
    VERSIONED_COMPOSITION identifier, taken from \
    VERSIONED_COMPOSITION.uid.value — a HIER_OBJECT_ID in UUID form \
    (`Resources.md` §\"Identifier types\").";

/// Describes `openehr-item-tag` on a directory commit.
pub(super) const DIRECTORY_ITEM_TAG: &str = "\
    Item tags to set on the directory's VERSIONED_OBJECT target; an empty \
    value removes all (`Requests_and_responses.md` §\"openehr-item-tag and \
    openehr-version-item-tag\", \"Usage in Requests\"). MAY be echoed back in \
    the response header of the same name.";

/// Describes `Prefer` on the replacement of a tag list.
pub(super) const TAG_LIST_PREFER: &str = "\
    `return=minimal` (the default when the header is absent — \
    `Requests_and_responses.md` §\"Representation details negotiation\": \"If \
    no `Prefer` header is provided, the default behavior is assumed to be \
    `return=minimal`\") answers `204 No Content`; `return=representation` \
    answers `200` with the full RESULTING tag list of the addressed \
    collection. `return=identifier` cannot be honoured — its released contract \
    is a body carrying \"only the identifier (e.g., the `uid`) of the affected \
    resource\" and an ITEM_TAG has no uid — so the server applies, and \
    declares, the default `return=minimal`; that resolution is OURS, \
    adjudicated. Whichever branch runs, the response states it in \
    `Preference-Applied`.";

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `openehr-version` / `openehr-audit-details` committal request headers.
//!
//! ITS-REST overview §"openehr-version and openehr-audit-details" makes it a
//! MUST that a service accept these custom request headers on the direct-commit
//! change-controlled writes — EHR creation included, since it commits the
//! bootstrap `EHR_STATUS` and `EHR_ACCESS` in a CONTRIBUTION (RM ehr
//! `master04-ehr_package.adoc` §EHR Creation) — and merge them with the server's
//! defaults: "None of these headers are mandatory, but whatever is provided it
//! MUST be merged with the default `VERSION` and `VERSION.audit_details` attributes
//! on commit runtime."
//!
//! Release-1.1.0 moved each attribute path into the header value: the names are
//! lowercase and the value is a comma-separated list of `attr_path.key="value"`
//! pairs, as in `openehr-audit-details: change_type.code_string="251"`. A header
//! MAY appear multiple times and all occurrences are merged. The deprecated
//! Release-1.0.3 forms carried the attribute path in the header NAME
//! (`openEHR-AUDIT_DETAILS.change_type` and siblings) with a bare `key="value"`
//! list in the value; §"Deprecated headers" keeps them "available for backward
//! compatibility", so they are still accepted, and the value-carrying form wins
//! on conflict. A client MAY supply `system_id` here, and when it is absent "the
//! server MUST set it to its own configured system identifier" — asserted at the
//! versioning seam, not in this layer.
//!
//! NOTE: the attributes of each header are named by the section's prose and its
//! worked example. "Whatever is provided it MUST be merged", so an attribute this
//! server cannot merge (a misspelt one, half of one, one given twice) is refused
//! and never left out: our own design.

use http::HeaderMap;
use indexmap::IndexMap;

use super::pair_list::{key_value_pairs, repeated, unknown};

use openehr_base::prelude::{HierObjectId, ObjectId, ObjectVersionId, PartyRef};
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData};
use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::{DvCodedText, PartyIdentified, PartyIdentifiedData, PartyProxy};

use ferroehr::service::version_update::{
    WriteRequest, change_type_coded, change_type_contradiction, lifecycle_state_coded,
    lifecycle_state_contradiction, plain_text, unstated_code,
};
use ferroehr::storage::version_repo::stated::Stated;
use ferroehr::versioning::audit::audit_base_mut;

/// New-form (Release-1.1.0) header names — the attribute path lives in the
/// value.
const H_VERSION: &str = "openehr-version";
const H_AUDIT_DETAILS: &str = "openehr-audit-details";

/// Deprecated (Release-1.0.3) header names: the attribute path is the name
/// suffix and the value a bare `key="value"` list, kept accepted per
/// §"Deprecated headers".
const H_DEP_LIFECYCLE: &str = "openEHR-VERSION.lifecycle_state";
/// The bare deprecated header name from the §"Deprecated headers" table.
const H_DEP_AUDIT_DETAILS_BARE: &str = "openEHR-AUDIT_DETAILS";
const H_DEP_CHANGE_TYPE: &str = "openEHR-AUDIT_DETAILS.change_type";
const H_DEP_DESCRIPTION: &str = "openEHR-AUDIT_DETAILS.description";
const H_DEP_COMMITTER: &str = "openEHR-AUDIT_DETAILS.committer";
const H_DEP_SYSTEM_ID: &str = "openEHR-AUDIT_DETAILS.system_id";

/// The attributes `openehr-version` takes.
const VERSION_TAKES: &[&str] = &["lifecycle_state.code_string", "lifecycle_state.value"];

/// The attributes `openehr-audit-details` takes. `time_committed` is none of
/// them: it "is always set by the server".
const AUDIT_TAKES: &[&str] = &[
    "change_type.code_string",
    "change_type.value",
    "description.value",
    "committer.name",
    "committer.external_ref.id",
    "committer.external_ref.namespace",
    "committer.external_ref.type",
    "system_id",
];

/// The stated attributes, each by its path.
type Attributes = IndexMap<String, String>;

/// A committal header: its name, the attribute the name itself carries, and
/// the attributes its lines take.
type HeaderLine<'a> = (&'a str, Option<&'a str>, &'a [&'a str]);

/// Returns the [`WriteRequest`] of a direct write of `data`: the merged
/// committal headers, and `preceding` as the version the caller names as
/// current.
///
/// `committer` is the server default the merge starts from, the request's
/// authenticated principal, so an unsupplied one is kept rather than clobbered.
/// Absent headers leave every commit attribute at the server default, and the
/// new form wins over the deprecated form on conflict.
///
/// # Errors
/// The refusals of [`merged_committal`].
pub(crate) fn write_request<T>(
    headers: &HeaderMap,
    committer: PartyProxy,
    data: T,
    preceding: Option<ObjectVersionId>,
) -> Result<WriteRequest<T>, ApiError> {
    let mut request = WriteRequest::new(data);
    request.preceding = preceding;
    if let Some((audit, lifecycle_state)) = merged_committal(headers, committer)? {
        request.audit = Some(audit);
        if let Some(stated) = lifecycle_state {
            request.lifecycle_state = Some(stated.defining_code.code_string);
            request.lifecycle_text = Some(Stated::of_text(stated.value));
        }
    }
    Ok(request)
}

/// Whether the lifecycle state the committal headers state lets the version lack
/// mandatory values ([`WriteRequest::may_lack_values`]); headers that do not
/// read state none, and [`write_request`] words their refusal.
pub(crate) fn may_lack_values(headers: &HeaderMap) -> bool {
    collect_attrs(headers).is_ok_and(|mut attrs| {
        let mut request = WriteRequest::new(());
        request.lifecycle_state = attrs.swap_remove("lifecycle_state.code_string");
        request.may_lack_values()
    })
}

/// Overlays already-collected committal attributes onto the two halves of a
/// commit envelope.
///
/// # Errors
/// The refusals of [`code`], [`description`] and [`build_committer`].
fn apply_attrs(
    lifecycle_state: &mut DvCodedText,
    commit_audit: &mut UpdateAudit,
    attrs: &Attributes,
) -> Result<(), ApiError> {
    let audit = audit_base_mut(commit_audit);
    if let Some((code, text)) = code(
        attrs,
        (H_VERSION, "lifecycle_state"),
        lifecycle_state_contradiction,
    )? {
        *lifecycle_state = lifecycle_state_coded(code);
        if let Some(text) = text {
            text.clone_into(&mut lifecycle_state.value);
        }
    }
    if let Some((code, text)) = code(
        attrs,
        (H_AUDIT_DETAILS, "change_type"),
        change_type_contradiction,
    )? {
        *audit.change_type = change_type_coded(code);
        if let Some(text) = text {
            text.clone_into(&mut audit.change_type.value);
        }
    }
    if let Some(text) = description(attrs)? {
        // The grammar carries the attribute pre-flattened as the
        // `description.value` subkey, so a header-borne description is always a
        // plain `DV_TEXT`: `DV_CODED_TEXT.defining_code` has no subkey to travel
        // in (overview §"openehr-version and openehr-audit-details").
        *audit.description = Some(plain_text(text));
    }
    if let Some(committer) = build_committer(attrs)? {
        *audit.committer = committer;
    }
    if let Some(system_id) = attrs.get("system_id") {
        *audit.system_id = Some(system_id.clone());
    }
    Ok(())
}

/// The stated code of a coded attribute, given as its header and its path, and
/// the text stated beside it.
///
/// Its `value` is the rubric of that code in the caller's own language (RM
/// `data_types` `DV_CODED_TEXT`), so `value` alone names no code, and beside the
/// code it is held to `contradiction` and kept.
///
/// # Errors
/// [`ApiError::BadRequest`] for a rubric without its code, and an empty code;
/// [`ApiError::Unprocessable`] for a rubric of another code.
fn code<'a>(
    attrs: &'a Attributes,
    (header, attribute): (&str, &str),
    contradiction: fn(&str, &str) -> Option<String>,
) -> Result<Option<(&'a str, Option<&'a str>)>, ApiError> {
    let stated = |member: &str| attrs.get(&format!("{attribute}.{member}"));
    if let (Some(code), Some(text)) = (stated("code_string"), stated("value"))
        && let Some(why) = contradiction(code, text)
    {
        return Err(ApiError::Unprocessable(format!(
            "the header {header} {why} in its {attribute}"
        )));
    }
    match stated("code_string").map(String::as_str) {
        Some("") => Err(ApiError::BadRequest(format!(
            "the header {header} gives {attribute}.code_string no code"
        ))),
        None if stated("value").is_some() => Err(ApiError::BadRequest(format!(
            "the header {header} gives {attribute}.value without its {attribute}.code_string, \
             which names the state or change"
        ))),
        code => Ok(code.map(|code| (code, stated("value").map(String::as_str)))),
    }
}

/// The stated description.
///
/// # Errors
/// [`ApiError::Unprocessable`] for an empty one (RM `data_types` `DV_TEXT`
/// `Valid_value`).
fn description(attrs: &Attributes) -> Result<Option<&str>, ApiError> {
    match attrs.get("description.value").map(String::as_str) {
        Some("") => Err(ApiError::Unprocessable(format!(
            "the header {H_AUDIT_DETAILS} gives an empty description.value, which breaks \
             DV_TEXT.Valid_value; leave it out for the server's own description"
        ))),
        text => Ok(text),
    }
}

/// [`write_request`] for a DELETE wire, which additionally refuses a committal
/// header naming a lifecycle state other than `523|deleted|`.
///
/// A DELETE on a change-controlled resource is the logical-deletion procedure,
/// and that procedure fixes the state (RM common
/// `master06-change_control_package.adoc` §Logical Deletion), so a header asking
/// for another state asks for two contradictory things at once. The overview's
/// merge duty cannot be honoured for such a value, and discarding it silently
/// would let the client believe its instruction was followed; `400` is the shape
/// class the overview assigns to "syntactically invalid header, parameter or
/// content". A DELETE with no lifecycle attribute, or one stating the
/// `523|deleted|` the operation already commits, is unaffected.
///
/// # Errors
/// The refusals of [`merged_committal`], and [`ApiError::BadRequest`] for a
/// lifecycle state other than `523|deleted|`.
pub(crate) fn delete_request(
    headers: &HeaderMap,
    committer: PartyProxy,
    preceding: Option<ObjectVersionId>,
) -> Result<WriteRequest, ApiError> {
    let mut request = WriteRequest::new(());
    request.preceding = preceding;
    if let Some((audit, lifecycle_state)) = merged_committal(headers, committer)? {
        if let Some(code) = lifecycle_state
            .as_ref()
            .map(|stated| stated.defining_code.code_string.as_str())
            && code != DELETED_LIFECYCLE
        {
            return Err(ApiError::BadRequest(format!(
                "openehr-version lifecycle_state.code_string={code:?} contradicts DELETE — \
                 a delete commits a {DELETED_LIFECYCLE}|deleted| version (RM common master06 \
                 §Logical Deletion)"
            )));
        }
        request.audit = Some(audit);
        request.lifecycle_text = lifecycle_state.map(|stated| Stated::of_text(stated.value));
    }
    Ok(request)
}

/// The `version_lifecycle_state` code a logical deletion commits (RM common
/// master06 §Logical Deletion; openEHR terminology `version lifecycle state`).
const DELETED_LIFECYCLE: &str = "523";

/// Parses the headers once and returns both halves of the merge: the
/// `UPDATE_AUDIT` attributes, seeded with `committer`, and the VERSION
/// `lifecycle_state` when one was supplied. `None` when the request
/// carried no committal header at all.
///
/// # Errors
/// [`ApiError::BadRequest`] for an attribute the header does not take, one given
/// twice, a list [`key_value_pairs`] cannot read, half of an attribute and a
/// malformed identifier; [`ApiError::Unprocessable`] for an empty description
/// and a rubric of another code.
fn merged_committal(
    headers: &HeaderMap,
    committer: PartyProxy,
) -> Result<Option<(UpdateAudit, Option<DvCodedText>)>, ApiError> {
    let attrs = collect_attrs(headers)?;
    if attrs.is_empty() {
        return Ok(None);
    }
    // The two coded members start unstated, so only a header-carried value
    // survives the merge: the service merges a non-empty code verbatim and falls
    // back to the operation's default on empty.
    let mut lifecycle_state = unstated_code();
    let mut commit_audit = UpdateAudit::UpdateAudit(UpdateAuditData {
        _type: None,
        system_id: None,
        change_type: unstated_code(),
        description: None,
        committer,
        additional_properties: std::collections::BTreeMap::new(),
    });
    apply_attrs(&mut lifecycle_state, &mut commit_audit, &attrs)?;
    Ok(Some((
        commit_audit,
        Some(lifecycle_state).filter(|stated| !stated.defining_code.code_string.is_empty()),
    )))
}

/// Collects the attributes of all committal headers.
///
/// The forms merge attribute by attribute, the dotted 1.0.3 names first, then
/// the bare deprecated name, then the current ones, so the current form wins
/// where two forms give one attribute. A code drops the text an older form
/// stated, which is the text of the older code (RM `data_types`,
/// `DV_CODED_TEXT`). Within one form an attribute is given once.
///
/// `openEHR-VERSION` needs no line of its own: it lowercases onto the current
/// name and is read there.
///
/// # Errors
/// The refusals of [`header_values`] and [`read_line`].
fn collect_attrs(headers: &HeaderMap) -> Result<Attributes, ApiError> {
    let mut attrs = Attributes::new();
    let forms: [&[HeaderLine<'_>]; 3] = [
        &[
            (H_DEP_LIFECYCLE, Some("lifecycle_state"), VERSION_TAKES),
            (H_DEP_CHANGE_TYPE, Some("change_type"), AUDIT_TAKES),
            (H_DEP_DESCRIPTION, Some("description"), AUDIT_TAKES),
            (H_DEP_COMMITTER, Some("committer"), AUDIT_TAKES),
            (H_DEP_SYSTEM_ID, Some("system_id"), AUDIT_TAKES),
        ],
        &[(H_DEP_AUDIT_DETAILS_BARE, None, AUDIT_TAKES)],
        &[
            (H_VERSION, None, VERSION_TAKES),
            (H_AUDIT_DETAILS, None, AUDIT_TAKES),
        ],
    ];
    for form in forms {
        let mut stated = Attributes::new();
        for (header, target, takes) in form {
            for raw in header_values(headers, header)? {
                read_line(&raw, (header, *target, takes), &mut stated)?;
            }
        }
        for (code, text) in [
            ("change_type.code_string", "change_type.value"),
            ("lifecycle_state.code_string", "lifecycle_state.value"),
        ] {
            if stated.contains_key(code) {
                attrs.shift_remove(text);
            }
        }
        attrs.extend(stated);
    }
    Ok(attrs)
}

/// Reads one line `raw` of `header` into `stated`, each attribute by its path:
/// the pair's own name (`change_type.code_string="251"`), or, for a header whose
/// name carries the attribute, the name after `target`.
///
/// # Errors
/// [`ApiError::BadRequest`] for a list [`key_value_pairs`] cannot read, an
/// attribute that is none of `takes`, and one `stated` holds already.
fn read_line(
    raw: &str,
    (header, target, takes): HeaderLine<'_>,
    stated: &mut Attributes,
) -> Result<(), ApiError> {
    for (name, value) in key_value_pairs(raw, header)? {
        let path = target.map_or_else(|| name.clone(), |target| format!("{target}.{name}"));
        // The two attributes with one value are written with and without `value`.
        let path = match path.as_str() {
            "description" => "description.value".to_owned(),
            "system_id.value" => "system_id".to_owned(),
            _ => path,
        };
        if !takes.contains(&path.as_str()) {
            return Err(unknown(header, &name, &takes.join(", ")));
        }
        if stated.insert(path, value).is_some() {
            return Err(repeated(header, &name));
        }
    }
    Ok(())
}

/// Returns every value of a possibly repeated request header.
///
/// A value that is not decodable as text is refused: dropping it would commit a
/// version whose audit attributes differ from the ones the client sent, with
/// nothing on the wire saying so. No openEHR spec governs undecodable header
/// bytes — our own design.
///
/// # Errors
/// [`ApiError::BadRequest`] naming the header whose value is not decodable.
fn header_values(headers: &HeaderMap, name: &str) -> Result<Vec<String>, ApiError> {
    headers
        .get_all(name)
        .iter()
        .map(|v| {
            v.to_str().map(str::to_owned).map_err(|e| {
                tracing::debug!(header = name, error = %e, "undecodable header value → 400");
                ApiError::BadRequest(format!(
                    "header {name} carries a value that is not decodable as text"
                ))
            })
        })
        .collect()
}

/// Builds a `PARTY_IDENTIFIED` committer from the stated `committer` attributes,
/// or `None` when there are none, which keeps the server default.
///
/// A reference that names no namespace or type is one to a `PERSON` in
/// `demographic`, as the section's worked example writes it: our own design.
///
/// # Errors
/// [`ApiError::BadRequest`] when `external_ref.id` is not a well-formed
/// `HIER_OBJECT_ID` (BASE `master05-identification_package.adoc` §Syntaxes), and
/// for the namespace or type of a reference with no `external_ref.id`.
fn build_committer(attrs: &Attributes) -> Result<Option<PartyProxy>, ApiError> {
    let stated = |member: &str| attrs.get(&format!("committer.{member}")).cloned();
    let (namespace, r#type) = (
        stated("external_ref.namespace"),
        stated("external_ref.type"),
    );
    let (name, ext_id) = (stated("name"), stated("external_ref.id"));
    if ext_id.is_none() && (namespace.is_some() || r#type.is_some()) {
        return Err(ApiError::BadRequest(format!(
            "the header {H_AUDIT_DETAILS} gives a committer.external_ref without its \
             committer.external_ref.id"
        )));
    }
    if name.is_none() && ext_id.is_none() {
        return Ok(None);
    }
    // `PARTY_REF.id` is an `OBJECT_ID`, here a `HIER_OBJECT_ID` whose lexical
    // form BASE `master05-identification_package.adoc` §Syntaxes defines. The
    // client-supplied text goes through the validating construction door, so a
    // malformed value is refused rather than stamped into an AUDIT_DETAILS.
    let external_ref = match ext_id {
        Some(id) => Some(PartyRef {
            namespace: namespace.unwrap_or_else(|| "demographic".to_owned()),
            r#type: r#type.unwrap_or_else(|| "PERSON".to_owned()),
            id: ObjectId::HierObjectId(HierObjectId::new(&id).map_err(|e| {
                ApiError::BadRequest(format!(
                    "openehr-audit-details committer external_ref.id {id:?} is not a \
                     well-formed HIER_OBJECT_ID: {e}"
                ))
            })?),
        }),
        None => None,
    };
    Ok(Some(PartyProxy::PartyIdentified(
        PartyIdentified::PartyIdentified(PartyIdentifiedData {
            external_ref: external_ref.map(Box::new),
            name,
            identifiers: None,
        }),
    )))
}

#[cfg(test)]
mod tests;

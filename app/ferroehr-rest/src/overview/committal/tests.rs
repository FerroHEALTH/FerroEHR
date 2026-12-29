// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The committal header merge, form by form, and what it refuses.

#![expect(
    clippy::disallowed_types,
    reason = "test fixtures and wire assertions are raw JSON by the testing rule \
              (.claude/rules/testing.md §Test-fixture construction)"
)]

use super::*;
use ferroehr::versioning::audit::{AuditBase, audit_base, text_value};
use http::{HeaderValue, header};
use openehr_its::rest::generated::common::UpdateAudit;

/// The request a header set merges into, seeded with the `default`
/// committer.
fn merged(h: &HeaderMap) -> WriteRequest<serde_json::Value> {
    write_request(
        h,
        party("default"),
        serde_json::json!({ "_type": "COMPOSITION" }),
        None,
    )
    .expect("well-formed committal headers")
}

/// The merged `UPDATE_AUDIT` attributes of a request that carried
/// committal headers.
fn audit_of(request: &WriteRequest<serde_json::Value>) -> AuditBase<'_> {
    audit_base(request.audit.as_ref().expect("headers present"))
}

/// The audit half of the one merge ([`write_request`]), the shape the
/// audit-only assertions below are about.
fn committal_audit_half(
    headers: &HeaderMap,
    committer: PartyProxy,
) -> Result<Option<UpdateAudit>, ApiError> {
    Ok(write_request(headers, committer, (), None)?.audit)
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.append(
            header::HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

// ── the BARE deprecated name (§"Deprecated headers" table) ──────────────

/// The table row `openEHR-AUDIT_DETAILS` "remain[s] available for
/// backward compatibility": the bare deprecated spelling carries the same
/// attribute-path-in-value grammar and merges like the new name.
#[test]
fn bare_deprecated_audit_details_name_is_accepted() {
    let h = headers(&[(
        H_DEP_AUDIT_DETAILS_BARE,
        "change_type.code_string=\"250\",description.value=\"legacy client\"",
    )]);
    let uv = merged(&h);
    assert_eq!(audit_of(&uv).change_type.defining_code.code_string, "250");
    assert_eq!(
        audit_of(&uv).description.map(text_value),
        Some("legacy client")
    );
}

/// Precedence: dotted 1.0.3 forms < bare deprecated name < the
/// Release-1.1.0 name (the new form wins on conflict).
#[test]
fn new_form_wins_over_bare_deprecated() {
    let h = headers(&[
        (H_DEP_AUDIT_DETAILS_BARE, "description.value=\"old\""),
        (H_AUDIT_DETAILS, "description.value=\"new\""),
    ]);
    let uv = merged(&h);
    assert_eq!(audit_of(&uv).description.map(text_value), Some("new"));

    let h = headers(&[
        (H_DEP_CHANGE_TYPE, "value=\"252\""),
        (H_DEP_AUDIT_DETAILS_BARE, "change_type.code_string=\"250\""),
    ]);
    let uv = merged(&h);
    assert_eq!(
        audit_of(&uv).change_type.defining_code.code_string,
        "250",
        "bare deprecated wins over the dotted 1.0.3 form"
    );
}

/// The merged audit must not leak the `direct()` placeholder change type
/// (`249|creation|`) as a client-supplied value: a header set without a
/// `change_type` yields an EMPTY code, which the service resolves to the
/// operation's default (`versioning::audit::merged_change_type`).
#[test]
fn merged_audit_blanks_the_placeholder_change_type() {
    let h = headers(&[(H_AUDIT_DETAILS, "description.value=\"why\"")]);
    let audit = committal_audit_half(
        &h,
        openehr_its::json::from_canonical_value(
            &serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "principal" }),
        )
        .expect("committer"),
    )
    .expect("well-formed committal headers")
    .expect("headers present");
    assert_eq!(audit_base(&audit).change_type.defining_code.code_string, "");
    assert_eq!(audit_base(&audit).description.map(text_value), Some("why"));

    let h = headers(&[(H_AUDIT_DETAILS, "change_type.code_string=\"250\"")]);
    let audit = committal_audit_half(
        &h,
        openehr_its::json::from_canonical_value(
            &serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "principal" }),
        )
        .expect("committer"),
    )
    .expect("well-formed committal headers")
    .expect("headers present");
    assert_eq!(
        audit_base(&audit).change_type.defining_code.code_string,
        "250"
    );

    assert!(
        committal_audit_half(
            &HeaderMap::new(),
            openehr_its::json::from_canonical_value(
                &serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "principal" })
            )
            .expect("committer")
        )
        .expect("well-formed committal headers")
        .is_none()
    );
}

// ── development-edition form (the worked example, lines 85–91) ───────────

#[test]
fn merges_dev_edition_form() {
    let h = headers(&[
        (H_VERSION, "lifecycle_state.code_string=\"523\""),
        (H_AUDIT_DETAILS, "change_type.code_string=\"251\""),
        (
            H_AUDIT_DETAILS,
            "description.value=\"An updated composition contribution description\"",
        ),
        (
            H_AUDIT_DETAILS,
            "committer.name=\"John Doe\",committer.external_ref.id=\"BC8132EA-8F4A-11E7-BB31-BE2E44B06B34\",committer.external_ref.namespace=\"demographic\",committer.external_ref.type=\"PERSON\"",
        ),
        (H_AUDIT_DETAILS, "system_id=\"example.openehr.systemid\""),
    ]);
    let uv = merged(&h);
    assert_eq!(uv.lifecycle_state.as_deref(), Some("523"));
    assert_eq!(audit_of(&uv).change_type.defining_code.code_string, "251");
    assert_eq!(
        audit_of(&uv).description.map(text_value),
        Some("An updated composition contribution description")
    );
    assert_eq!(audit_of(&uv).system_id, Some("example.openehr.systemid"));
    let committer = openehr_its::json::to_canonical_value(&audit_of(&uv).committer);
    assert_eq!(committer["_type"], "PARTY_IDENTIFIED");
    assert_eq!(committer["name"], "John Doe");
    assert_eq!(committer["external_ref"]["namespace"], "demographic");
    assert_eq!(committer["external_ref"]["type"], "PERSON");
    assert_eq!(
        committer["external_ref"]["id"]["value"],
        "BC8132EA-8F4A-11E7-BB31-BE2E44B06B34"
    );
}

#[test]
fn dev_edition_committer_is_party_identified() {
    let h = headers(&[(
        H_AUDIT_DETAILS,
        "committer.name=\"Jane\",committer.external_ref.id=\"BC8132EA-8F4A-11E7-BB31-BE2E44B06B34\"",
    )]);
    let uv = merged(&h);
    assert!(
        matches!(audit_of(&uv).committer, PartyProxy::PartyIdentified(_)),
        "expected PARTY_IDENTIFIED, got {:?}",
        audit_of(&uv).committer
    );
}

// ── deprecated Release-1.0.3 form still accepted (§Deprecated headers) ───

#[test]
fn merges_deprecated_dotted_name_form() {
    let h = headers(&[
        (H_DEP_LIFECYCLE, "code_string=\"523\""),
        (H_DEP_CHANGE_TYPE, "code_string=\"251\""),
        (H_DEP_DESCRIPTION, "value=\"An updated composition\""),
        (H_DEP_SYSTEM_ID, "value=\"legacy.systemid\""),
    ]);
    let uv = merged(&h);
    assert_eq!(uv.lifecycle_state.as_deref(), Some("523"));
    assert_eq!(audit_of(&uv).change_type.defining_code.code_string, "251");
    assert_eq!(
        audit_of(&uv).description.map(text_value),
        Some("An updated composition")
    );
    assert_eq!(audit_of(&uv).system_id, Some("legacy.systemid"));
}

#[test]
fn new_form_wins_on_conflict() {
    let h = headers(&[
        // Deprecated says 249, new form says 251 → new form wins.
        (H_DEP_CHANGE_TYPE, "code_string=\"249\""),
        (H_AUDIT_DETAILS, "change_type.code_string=\"251\""),
    ]);
    let uv = merged(&h);
    assert_eq!(audit_of(&uv).change_type.defining_code.code_string, "251");
}

/// A header set supplying only `description` keeps the SEEDED principal
/// as committer — the merge replaces "whatever is provided", never the
/// default (overview §"openehr-version and openehr-audit-details").
#[test]
fn merged_audit_keeps_the_seeded_principal_committer() {
    let seed = openehr_its::json::from_canonical_value(&serde_json::json!({
        "_type": "PARTY_IDENTIFIED", "name": "dr-alice"
    }))
    .expect("committer");
    let h = headers(&[(H_AUDIT_DETAILS, "description.value=\"why\"")]);
    let audit = committal_audit_half(&h, seed)
        .expect("well-formed committal headers")
        .expect("headers present");
    let committer = openehr_its::json::to_canonical_value(audit_base(&audit).committer);
    assert_eq!(
        committer["name"], "dr-alice",
        "principal survives a partial header set"
    );

    // A header-supplied committer still wins over the seed.
    let seed = openehr_its::json::from_canonical_value(&serde_json::json!({
        "_type": "PARTY_IDENTIFIED", "name": "dr-alice"
    }))
    .expect("committer");
    let h = headers(&[(H_AUDIT_DETAILS, "committer.name=\"Locum\"")]);
    let audit = committal_audit_half(&h, seed)
        .expect("well-formed committal headers")
        .expect("headers present");
    let committer = openehr_its::json::to_canonical_value(audit_base(&audit).committer);
    assert_eq!(committer["name"], "Locum");
}

/// `write_request` carries BOTH halves of the merge from ONE parse: the
/// `UPDATE_AUDIT` attributes and the VERSION `lifecycle_state` the
/// `openehr-version` header supplied (the worked example's
/// `lifecycle_state.code_string` line).
#[test]
fn write_request_carries_audit_and_lifecycle() {
    let h = headers(&[
        (H_VERSION, "lifecycle_state.code_string=\"553\""),
        (H_AUDIT_DETAILS, "description.value=\"why\""),
    ]);
    let committal =
        write_request(&h, party("principal"), (), None).expect("well-formed committal headers");
    assert_eq!(committal.lifecycle_state.as_deref(), Some("553"));
    assert_eq!(
        audit_base(committal.audit.as_ref().expect("headers present"))
            .description
            .map(text_value),
        Some("why")
    );
    // No client `change_type` ⇒ empty, so the service applies the
    // operation's default.
    assert_eq!(
        audit_base(committal.audit.as_ref().expect("headers present"))
            .change_type
            .defining_code
            .code_string,
        ""
    );
}

/// An unsupplied attribute keeps the SERVER default: the seeded committer
/// survives a header set that names no `committer`, and an absent
/// `openehr-version` leaves `lifecycle_state` unset (the service default
/// `532|complete|` stands). "Whatever is provided it MUST be merged" —
/// nothing more.
#[test]
fn write_request_keeps_unsupplied_defaults() {
    let h = headers(&[(H_AUDIT_DETAILS, "description.value=\"why\"")]);
    let committal =
        write_request(&h, party("principal"), (), None).expect("well-formed committal headers");
    assert_eq!(committal.lifecycle_state, None);
    let committer = openehr_its::json::to_canonical_value(
        audit_base(committal.audit.as_ref().expect("headers present")).committer,
    );
    assert_eq!(committer["name"], "principal");

    // A supplied committer overrides the seed.
    let h = headers(&[(H_AUDIT_DETAILS, "committer.name=\"Dr Chart\"")]);
    let committal =
        write_request(&h, party("principal"), (), None).expect("well-formed committal headers");
    let committer = openehr_its::json::to_canonical_value(
        audit_base(committal.audit.as_ref().expect("headers present")).committer,
    );
    assert_eq!(committer["name"], "Dr Chart");

    let none = write_request(&HeaderMap::new(), party("principal"), (), None)
        .expect("well-formed committal headers");
    assert!(none.audit.is_none() && none.lifecycle_state.is_none());
}

/// "Whatever is provided it MUST be merged": what this server cannot merge
/// is refused, so no version is committed under another audit than was sent.
#[test]
fn an_attribute_that_cannot_be_merged_is_refused() {
    for (header, value) in [
        // Misspelt, of the other header, and one the server sets itself.
        (H_AUDIT_DETAILS, r#"change_type.code="250""#),
        (H_AUDIT_DETAILS, r#"comitter.name="Jane""#),
        (H_AUDIT_DETAILS, r#"committer.identifiers="1""#),
        (H_AUDIT_DETAILS, r#"lifecycle_state.code_string="553""#),
        (H_VERSION, r#"change_type.code_string="250""#),
        (H_AUDIT_DETAILS, r#"time_committed="2026-01-01T00:00:00Z""#),
        (H_VERSION, r#"lifecycle_state="553""#),
        // Half of one.
        (H_AUDIT_DETAILS, r#"change_type.value="amendment""#),
        (H_VERSION, r#"lifecycle_state.value="incomplete""#),
        (H_VERSION, r#"lifecycle_state.code_string="""#),
        (H_AUDIT_DETAILS, r#"committer.external_ref.type="PERSON""#),
        (
            H_AUDIT_DETAILS,
            r#"committer.name="Jane",committer.external_ref.namespace="demographic""#,
        ),
        // Given twice, or not readable.
        (
            H_AUDIT_DETAILS,
            r#"description.value="a",description.value="b""#,
        ),
        (H_AUDIT_DETAILS, r#"description="a",description.value="b""#),
        (H_AUDIT_DETAILS, r#"description.value="a" more"#),
        (H_AUDIT_DETAILS, r#"description.value="a"#),
        (H_VERSION, "553"),
        (H_DEP_CHANGE_TYPE, r#"code="250""#),
        (H_DEP_LIFECYCLE, r#"value="incomplete""#),
    ] {
        let refused = write_request(&headers(&[(header, value)]), party("p"), (), None);
        assert!(
            matches!(refused, Err(ApiError::BadRequest(_))),
            "{header}: {value}: {refused:?}"
        );
    }
    let empty = headers(&[(H_AUDIT_DETAILS, r#"description.value="""#)]);
    let refused = write_request(&empty, party("p"), (), None);
    assert!(
        matches!(refused, Err(ApiError::Unprocessable(_))),
        "DV_TEXT.Valid_value: {refused:?}"
    );
}

/// The lines of a header merge, and an attribute two of them give is refused.
#[test]
fn an_attribute_two_lines_give_is_refused() {
    let h = headers(&[
        (H_AUDIT_DETAILS, r#"change_type.code_string="250""#),
        (H_AUDIT_DETAILS, r#"change_type.code_string="251""#),
    ]);
    let refused = write_request(&h, party("p"), (), None);
    assert!(
        matches!(refused, Err(ApiError::BadRequest(_))),
        "{refused:?}"
    );
}

/// The two forms merge by attribute, so an older name beside a current one
/// loses nothing that the current one does not give itself.
#[test]
fn the_deprecated_form_keeps_what_the_current_one_does_not_give() {
    let h = headers(&[
        (H_DEP_COMMITTER, r#"name="Jane""#),
        (
            H_AUDIT_DETAILS,
            r#"committer.external_ref.id="BC8132EA-8F4A-11E7-BB31-BE2E44B06B34""#,
        ),
    ]);
    let committer = openehr_its::json::to_canonical_value(&audit_of(&merged(&h)).committer);
    assert_eq!(committer["name"], "Jane");
    assert_eq!(committer["external_ref"]["type"], "PERSON");
}

/// A text belongs to the code it was stated with, so an older form's text does
/// not stand beside the code a current form gives (RM `data_types`
/// `DV_CODED_TEXT`).
#[test]
fn an_older_forms_text_goes_with_its_code() {
    let request = merged(&headers(&[
        (H_DEP_CHANGE_TYPE, r#"code_string="249",value="aanmaak""#),
        (H_AUDIT_DETAILS, r#"change_type.code_string="250""#),
        (H_DEP_LIFECYCLE, r#"code_string="532",value="volledig""#),
        (H_VERSION, r#"lifecycle_state.code_string="553""#),
    ]));
    let change_type = &audit_of(&request).change_type;
    assert_eq!(change_type.defining_code.code_string, "250");
    assert_eq!(change_type.value, "amendment");
    assert_eq!(request.lifecycle_state.as_deref(), Some("553"));
    assert_eq!(
        request.lifecycle_text,
        Some(Stated::of_text("incomplete".to_owned()))
    );
}

/// The text beside a code is read as it is stated, in any language, and a code
/// alone carries openEHR's rubric.
#[test]
fn the_text_beside_a_code_is_read() {
    for (stated, text) in [
        (r#",change_type.value="amendment""#, "amendment"),
        (r#",change_type.value="aanvulling""#, "aanvulling"),
        ("", "amendment"),
    ] {
        let header = format!(r#"change_type.code_string="250"{stated}"#);
        let request = merged(&headers(&[(H_AUDIT_DETAILS, header.as_str())]));
        let change_type = &audit_of(&request).change_type;
        assert_eq!(change_type.defining_code.code_string, "250");
        assert_eq!(change_type.value, text);
    }
    let request = merged(&headers(&[(
        H_VERSION,
        r#"lifecycle_state.code_string="553",lifecycle_state.value="onvolledig""#,
    )]));
    assert_eq!(request.lifecycle_state.as_deref(), Some("553"));
    assert_eq!(
        request.lifecycle_text,
        Some(Stated::of_text("onvolledig".to_owned()))
    );
}

/// A rubric openEHR gives another code of the group names a second change or
/// state beside the code's (RM `data_types` `DV_CODED_TEXT`).
#[test]
fn a_rubric_of_another_code_is_unprocessable() {
    for (header, value) in [
        (
            H_AUDIT_DETAILS,
            r#"change_type.code_string="250",change_type.value="modification""#,
        ),
        (
            H_VERSION,
            r#"lifecycle_state.code_string="532",lifecycle_state.value="incomplete""#,
        ),
    ] {
        let refused = write_request(&headers(&[(header, value)]), party("p"), (), None);
        assert!(
            matches!(refused, Err(ApiError::Unprocessable(_))),
            "{value}: {refused:?}"
        );
    }
}

fn party(name: &str) -> PartyProxy {
    openehr_its::json::from_canonical_value(
        &serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": name }),
    )
    .unwrap()
}

/// No committal header leaves every attribute at the server default:
/// no audit and no lifecycle state reach the service, which then commits
/// `532|complete|` under its own audit.
#[test]
fn absent_headers_leave_defaults() {
    let request = merged(&HeaderMap::new());
    assert!(request.audit.is_none());
    assert_eq!(request.lifecycle_state, None);
    assert!(request.signature.is_none() && request.attestations.is_empty());
}

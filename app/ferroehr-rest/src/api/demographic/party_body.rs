// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The party request body, decoded into the RM type of the routed kind
//! through the active profile's acceptance boundary.

use http::HeaderMap;

use openehr_its::rest::runtime::ApiError;
use openehr_rm::prelude::{Agent, Group, Organisation, Party, Person, Role};

use crate::negotiate;
use ferroehr::service::content::Content;
use ferroehr::service::demographic::types::PartyKind;

/// Decodes a party request body into the concrete `openehr-rm` party type of the
/// routed kind, carried as the RM `PARTY` the service seam takes.
///
/// The routed kind picks the type, so a body whose `_type` names a different
/// party class is refused by the strict reader itself — the parse class, `400`
/// (overview `Requests_and_responses.md` §HTTP status codes). A draft that lacks
/// a mandatory value is handed on as its value ([`negotiate::decode::draft`]).
pub(super) fn decode_party_body(
    kind: PartyKind,
    h: &HeaderMap,
    body: &bytes::Bytes,
    profile: ferroehr::config::profile::SpecProfile,
) -> Result<Content<Party>, ApiError> {
    match kind {
        PartyKind::Agent => rm_party::<openehr_rm::v1_1::demographic::agent::Agent, Agent>(
            h,
            body,
            kind.rm_type(),
            profile,
        )
        .map(|content| content.map(Party::from)),
        PartyKind::Group => rm_party::<openehr_rm::v1_1::demographic::group::Group, Group>(
            h,
            body,
            kind.rm_type(),
            profile,
        )
        .map(|content| content.map(Party::from)),
        PartyKind::Organisation => rm_party::<
            openehr_rm::v1_1::demographic::organisation::Organisation,
            Organisation,
        >(h, body, kind.rm_type(), profile)
        .map(|content| content.map(Party::from)),
        PartyKind::Person => rm_party::<openehr_rm::v1_1::demographic::person::Person, Person>(
            h,
            body,
            kind.rm_type(),
            profile,
        )
        .map(|content| content.map(Party::from)),
        PartyKind::Role => rm_party::<openehr_rm::v1_1::demographic::role::Role, Role>(
            h,
            body,
            kind.rm_type(),
            profile,
        )
        .map(|content| content.map(Party::from)),
    }
}

/// Decodes one concrete party kind through the active profile's acceptance
/// boundary.
///
/// Under the stable profile a canonical-JSON body is read by the RM 1.1.0
/// generation's own strict reader first, because that generation's surface
/// admits `PARTY.reverse_relationships`
/// (`RM/docs/UML/classes/org.openehr.rm.demographic.party.adoc` 1.1.0, removed
/// in the development line by SPECRM-124) and the development reader would
/// refuse it as an undeclared key. The validated value then enters the typed
/// core with that attribute dropped: SPECRM-124 records it as the computed
/// inverse of `relationships`, so the server re-derives it.
fn rm_party<Stable, Current>(
    h: &HeaderMap,
    body: &bytes::Bytes,
    rm_type: &str,
    profile: ferroehr::config::profile::SpecProfile,
) -> Result<Content<Current>, ApiError>
where
    Stable: serde::de::DeserializeOwned + serde::Serialize,
    Current: openehr_its::xml::runtime::FromXml + serde::de::DeserializeOwned,
{
    let stable_json = profile == ferroehr::config::profile::SpecProfile::Stable
        && matches!(
            negotiate::content_type_format(h),
            Some(negotiate::WireFormat::CanonicalJson)
        );
    if !stable_json {
        return negotiate::decode::rm_content::<Current>(h, body, rm_type);
    }
    let json = std::str::from_utf8(body)
        .map_err(|e| ApiError::BadRequest(format!("body is not UTF-8: {e}")))?;
    let _sender = openehr_base::omission::from_sender();
    let released: Stable = match openehr_its::json::from_canonical_json(json) {
        Ok(released) => released,
        Err(e) => {
            return released_draft(h, body, rm_type)
                .map(Content::Lacking)
                .ok_or_else(|| negotiate::decode::canonical_json_refusal(json, &e));
        }
    };
    let mut value = openehr_its::json::to_canonical_value(&released);
    if let serde_json::Value::Object(map) = &mut value {
        map.remove("reverse_relationships");
    }
    openehr_its::json::from_canonical_value::<Current>(&value)
        .map(Content::Read)
        .map_err(|e| ApiError::BadRequest(format!("invalid canonical JSON body: {e}")))
}

/// The draft of a party `body` under the stable profile
/// ([`negotiate::decode::draft`]), without the `reverse_relationships` RM 1.1.0
/// defines: the server derives them, and a read of the party shows them. `None`
/// as well when they are none.
fn released_draft(h: &HeaderMap, body: &bytes::Bytes, rm_type: &str) -> Option<serde_json::Value> {
    use openehr_base::containers::NonEmptyVec;
    use openehr_base::v1_2::base_types::identification::locatable_ref::LocatableRef;
    negotiate::decode::refuse_repeated_names(body).ok()?;
    // NOTE: a body that is no JSON object is no draft; the strict reader words its refusal.
    let mut value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let derived = value.as_object_mut()?.remove("reverse_relationships");
    if let Some(derived) = derived.filter(|derived| !derived.is_null()) {
        openehr_its::json::from_canonical_value::<NonEmptyVec<LocatableRef>>(&derived).ok()?;
    }
    negotiate::decode::draft(h, &value.to_string().into(), rm_type)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroehr::config::profile::SpecProfile;
    use serde_json::json;

    fn json_headers() -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        );
        h
    }

    /// A minimal RM-valid PERSON body (raw JSON: client-simulation input).
    fn person_body() -> serde_json::Value {
        json!({
            "_type": "PERSON",
            "name": { "_type": "DV_TEXT", "value": "PERSON" },
            "archetype_node_id": "openEHR-DEMOGRAPHIC-PERSON.person.v1",
            "identities": [{
                "_type": "PARTY_IDENTITY",
                "name": { "_type": "DV_TEXT", "value": "legal identity" },
                "archetype_node_id": "at0002",
                "details": {
                    "_type": "ITEM_TREE",
                    "name": { "_type": "DV_TEXT", "value": "tree" },
                    "archetype_node_id": "at0003"
                }
            }]
        })
    }

    /// The same body carrying the RM 1.1.0 `reverse_relationships` surface.
    fn person_body_with_reverse_relationships() -> serde_json::Value {
        let mut body = person_body();
        body["reverse_relationships"] = json!([{
            "_type": "LOCATABLE_REF",
            "namespace": "local",
            "type": "PARTY_RELATIONSHIP",
            "id": {
                "_type": "HIER_OBJECT_ID",
                "value": "11111111-1111-4111-8111-111111111111"
            }
        }]);
        body
    }

    fn decode(profile: SpecProfile, body: &serde_json::Value) -> Result<Party, ApiError> {
        let content = decode_party_body(
            PartyKind::Person,
            &json_headers(),
            &bytes::Bytes::from(body.to_string()),
            profile,
        )?;
        match content {
            Content::Read(party) => Ok(party),
            Content::Lacking(_) => panic!("no lifecycle state lets it lack anything"),
        }
    }

    /// A draft its application read under the stable profile shows the derived
    /// references, and is saved again with them.
    #[test]
    fn a_stable_draft_may_lack_values_and_drops_the_derived_references() {
        let mut body = person_body_with_reverse_relationships();
        body.as_object_mut().unwrap().remove("identities");
        let mut h = json_headers();
        h.insert(
            "openehr-version",
            http::HeaderValue::from_static("lifecycle_state.code_string=\"553\""),
        );
        let read = |h: &HeaderMap, body: &serde_json::Value| {
            let bytes = bytes::Bytes::from(body.to_string());
            decode_party_body(PartyKind::Person, h, &bytes, SpecProfile::Stable)
        };
        let Ok(Content::Lacking(value)) = read(&h, &body) else {
            panic!("a draft may lack its identities");
        };
        assert!(value.get("reverse_relationships").is_none());
        assert!(read(&json_headers(), &body).is_err(), "complete by default");
        body["reverse_relationships"] = json!([]);
        assert!(read(&h, &body).is_err(), "an empty list is wrong");
    }

    /// The stable profile accepts `PARTY.reverse_relationships` — the RM
    /// 1.1.0 released surface (`party.adoc` 1.1.0; removed by SPECRM-124 in
    /// the development line) — and the value enters the typed core with the
    /// derived attribute dropped.
    #[test]
    fn stable_profile_accepts_reverse_relationships() {
        let decoded = decode(
            SpecProfile::Stable,
            &person_body_with_reverse_relationships(),
        )
        .unwrap();
        let Party::Person(person) = decoded else {
            panic!("expected a PERSON");
        };
        assert_eq!(person.identities.len(), 1);
    }

    /// The development profile keeps refusing the removed attribute — the
    /// refusal twin pinning that the boundary widens ONLY the stable
    /// profile.
    #[test]
    fn development_profile_still_refuses_reverse_relationships() {
        let err = decode(
            SpecProfile::Development,
            &person_body_with_reverse_relationships(),
        )
        .expect_err("the development reader refuses the undeclared key");
        assert!(
            format!("{err:?}").contains("reverse_relationships"),
            "{err:?}"
        );
    }

    /// The stable boundary VALIDATES the attribute against RM 1.1.0 — a
    /// defective `reverse_relationships` value is a 400, never blind-stripped.
    #[test]
    fn stable_profile_validates_the_attribute_it_accepts() {
        let mut body = person_body();
        body["reverse_relationships"] =
            json!([{ "_type": "DV_TEXT", "value": "not a LOCATABLE_REF" }]);
        assert!(decode(SpecProfile::Stable, &body).is_err());
        // An empty list violates the container bound just the same.
        let mut body = person_body();
        body["reverse_relationships"] = json!([]);
        assert!(decode(SpecProfile::Stable, &body).is_err());
    }

    /// A body without the removed attribute decodes identically under both
    /// profiles — the boundary is transparent for shared surface.
    #[test]
    fn plain_bodies_decode_under_both_profiles() {
        assert!(decode(SpecProfile::Stable, &person_body()).is_ok());
        assert!(decode(SpecProfile::Development, &person_body()).is_ok());
    }
}

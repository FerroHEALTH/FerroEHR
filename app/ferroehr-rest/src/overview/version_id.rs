// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Wire-string decoding for the EHR-core routes: path/header identifiers into
//! the service's native argument types (`uuid::Uuid`,
//! [`openehr_base::prelude::ObjectVersionId`]).
//!
//! The native service API is protocol-free: it takes RM/BASE
//! identifier types, not raw wire strings. Turning a path parameter such as
//! `{ehr_id}` or `{version_uid}` into those types is the protocol adapter's
//! decode job — it lives here, at the ITS-REST edge, and every malformed value
//! surfaces as `400 Bad Request` ([`ApiError::BadRequest`]).
//!
//! Spec: BASE 1.3.0 `object_version_id.adoc` — an `OBJECT_VERSION_ID` is exactly
//! three `::`-delimited parts (`object_id '::' creating_system_id '::'
//! version_tree_id`); the strict parse is `ObjectVersionId::from_str`. A
//! `uid_based_id`/`versioned_object_uid` path segment is either a bare
//! `HIER_OBJECT_ID` (a UUID) or a full `OBJECT_VERSION_ID` — that one is
//! decoded by the platform library's single decoder
//! ([`ferroehr::versioning::object_version_id::parse_uid_based_id`]), because
//! the POLICY it applies (a versioned object is keyed by its `object_id` UUID,
//! and a version resolves to a storage tree position) belongs to the storage
//! model, not to the protocol edge.

use std::str::FromStr;

use ferroehr::ids::{EhrId, VoId};
use ferroehr::versioning::object_version_id::entity_tag_value;
use http::{HeaderMap, header};
use openehr_base::prelude::ObjectVersionId;
use openehr_its::rest::runtime::ApiError;
use uuid::Uuid;

/// Parse an `{ehr_id}` path parameter into its UUID.
///
/// # Errors
/// [`ApiError::BadRequest`] if `raw` is not a UUID.
#[expect(
    clippy::map_err_ignore,
    reason = "`uuid::Error` carries only \"this is not a UUID\", which the wire \
              message already states; the body text is pinned by the conformance \
              catalogue and must not gain parser detail"
)]
pub(crate) fn parse_ehr_id(raw: &str) -> Result<EhrId, ApiError> {
    Uuid::parse_str(raw)
        .map(EhrId)
        .map_err(|_| ApiError::BadRequest(format!("invalid EHR id: {raw}")))
}

/// Parse a UUID path parameter (a bare `HIER_OBJECT_ID`: a versioned-object or
/// contribution uid).
///
/// # Errors
/// [`ApiError::BadRequest`] if `raw` is not a UUID.
#[expect(
    clippy::map_err_ignore,
    reason = "`uuid::Error` carries only \"this is not a UUID\", which the wire \
              message already states; the body text is pinned by the conformance \
              catalogue and must not gain parser detail"
)]
pub(crate) fn parse_uuid(raw: &str, what: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(raw).map_err(|_| ApiError::BadRequest(format!("invalid {what}: {raw}")))
}

/// Parse the id of a versioned object an admin request names.
///
/// # Errors
/// [`ApiError::BadRequest`] if `raw` is not a UUID.
pub(crate) fn parse_vo_id(raw: &str) -> Result<VoId, ApiError> {
    parse_uuid(raw, "versioned object id").map(VoId)
}

/// Parse the id of a demographic PARTY an admin request names.
///
/// # Errors
/// [`ApiError::BadRequest`] if `raw` is not a UUID.
pub(crate) fn parse_party_id(raw: &str) -> Result<VoId, ApiError> {
    parse_uuid(raw, "party id").map(VoId)
}

/// Parse a full `{version_uid}` path parameter into a BASE
/// [`openehr_base::prelude::ObjectVersionId`].
///
/// # Errors
/// [`ApiError::BadRequest`] if `raw` is not a well-formed `OBJECT_VERSION_ID`.
pub(crate) fn parse_version_uid(raw: &str) -> Result<ObjectVersionId, ApiError> {
    ObjectVersionId::from_str(raw)
        .map_err(|e| ApiError::BadRequest(format!("malformed OBJECT_VERSION_ID {raw:?}: {e}")))
}

/// The `object_id` of an `OBJECT_VERSION_ID` as a UUID (this CDR keys versioned
/// objects by UUID), or `None` if the `object_id` is some other `UID` form.
pub(crate) fn object_id_uuid(ovid: &ObjectVersionId) -> Option<Uuid> {
    use openehr_base::prelude::Uid;
    match ovid.object_id() {
        Uid::Uuid(u) => Some(*u.value()),
        _ => None,
    }
}

/// The `preceding_version_uid` for an operation whose `If-Match` is required
/// (`ehr_status_update`, `composition_update`, `directory_update`,
/// `directory_delete`): the quoted `OBJECT_VERSION_ID`, weak (`W/"…"`) or
/// bare (§"Deprecated headers"), read by [`entity_tag_value`].
///
/// NOTE: ITS-REST names no status for a malformed `If-Match`; an unparseable
/// one is `400 Bad Request`, never a skipped precondition.
pub(crate) fn require_if_match(if_match: &str) -> Result<ObjectVersionId, ApiError> {
    let value = entity_tag_value(if_match);
    let token = value.as_ref();
    if token.is_empty() {
        return Err(ApiError::BadRequest(
            "If-Match is required for this operation but was empty".to_owned(),
        ));
    }
    ObjectVersionId::from_str(token).map_err(|e| {
        ApiError::BadRequest(format!(
            "If-Match must be a quoted OBJECT_VERSION_ID; {token:?} is malformed: {e}"
        ))
    })
}

/// The one `If-Match` field line of the request as it was sent, or `None` when
/// the request sends none.
///
/// # Errors
/// [`ApiError::BadRequest`] when the header is given more than once or is not
/// text: ITS-REST `parameters/header/If-Match.yaml` makes it one `version_uid`,
/// and a received precondition is never skipped (overview §"If-Match and
/// accidental overwrites").
pub(crate) fn if_match_field(headers: &HeaderMap) -> Result<Option<&str>, ApiError> {
    let mut lines = headers.get_all(header::IF_MATCH).iter();
    let Some(line) = lines.next() else {
        return Ok(None);
    };
    if lines.next().is_some() {
        return Err(ApiError::BadRequest(
            "the header `If-Match` is given more than once".to_owned(),
        ));
    }
    line.to_str().map(Some).map_err(|_opaque| {
        ApiError::BadRequest("the header `If-Match` is not visible ASCII text".to_owned())
    })
}

/// The `If-Match` request header read by [`entity_tag_value`] as the bare value it
/// names, or `None` when the header is absent.
///
/// A present-but-empty header yields `Some("")`, which the service refuses as a
/// malformed precondition: a received `If-Match` MUST be honoured (overview
/// §"If-Match and accidental overwrites"), never read as no precondition.
///
/// # Errors
/// The refusals of [`if_match_field`].
pub(crate) fn if_match(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    Ok(if_match_field(headers)?.map(|raw| entity_tag_value(raw).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every ITS-REST path identifier has a parser here for its class: a
    /// `HIER_OBJECT_ID` is read as the UUID the OAS declares (`format: uuid`,
    /// [`parse_ehr_id`], [`parse_uuid`]), an `OBJECT_VERSION_ID` by
    /// [`parse_version_uid`], and a `UID_BASED_ID` by the platform's
    /// `parse_uid_based_id`. A re-vendored OAS that gives a `HIER_OBJECT_ID`
    /// another form fails here before it reaches the UUID-keyed storage.
    #[test]
    fn every_path_identifier_class_has_its_parser() {
        use openehr_its::rest::generated::{admin, definition, demographic, ehr, query, system};
        use openehr_its::rest::routes::{IdentifierClass, Param, ParamKind, ParamLocation};
        let tables: [&[&[Param]]; 6] = [
            admin::ROUTE_PARAMS,
            definition::ROUTE_PARAMS,
            demographic::ROUTE_PARAMS,
            ehr::ROUTE_PARAMS,
            query::ROUTE_PARAMS,
            system::ROUTE_PARAMS,
        ];
        let mut classes = std::collections::BTreeSet::new();
        for row in tables.into_iter().flatten() {
            for p in row.iter().filter(|p| p.location == ParamLocation::Path) {
                let Some(class) = p.identifier else { continue };
                classes.insert(class.as_str());
                match class {
                    IdentifierClass::HierObject => {
                        assert_eq!(p.kind, ParamKind::Uuid, "{}", p.name);
                    }
                    IdentifierClass::ObjectVersion => {
                        assert!(parse_version_uid(UID).is_ok(), "{}", p.name);
                    }
                    IdentifierClass::UidBased => {
                        assert!(
                            ferroehr::versioning::object_version_id::parse_uid_based_id(UID)
                                .is_ok(),
                            "{}",
                            p.name
                        );
                    }
                }
            }
        }
        assert_eq!(
            classes.into_iter().collect::<Vec<_>>(),
            ["HIER_OBJECT_ID", "OBJECT_VERSION_ID", "UID_BASED_ID"]
        );
    }

    const UID: &str = "8849182c-82ad-4088-a07f-48ead4180515::openEHRSys.example.com::2";

    #[test]
    fn if_match_handles_weak_and_bare() {
        let read = |value: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::IF_MATCH,
                http::HeaderValue::from_str(value).expect("header text"),
            );
            if_match(&headers).expect("one text line")
        };
        assert_eq!(read(&format!("W/\"{UID}\"")).as_deref(), Some(UID));
        assert_eq!(read(&format!("\"{UID}\"")).as_deref(), Some(UID));
        assert_eq!(read(UID).as_deref(), Some(UID));
        assert!(require_if_match(&format!("  W/\"{UID}\"  ")).is_ok());
    }

    /// RFC 9110 §8.8.3: `weak = %s"W/"`, case-sensitive, so `w/"…"` is no entity
    /// tag; and ITS-REST `If-Match.yaml` names a `version_uid`, which a version
    /// number alone is not.
    #[test]
    fn a_lower_case_weak_prefix_and_a_bare_version_number_are_refused() {
        for value in [format!("w/\"{UID}\""), "2".to_owned(), "\"2\"".to_owned()] {
            assert!(
                matches!(require_if_match(&value), Err(ApiError::BadRequest(_))),
                "If-Match {value:?} must be refused"
            );
        }
    }

    /// A header given twice, or holding octets that are not text, states a
    /// precondition nobody can judge, which is never read as none.
    #[test]
    fn an_unreadable_if_match_is_refused() {
        assert_eq!(if_match(&HeaderMap::new()).expect("absent"), None);
        let mut twice = HeaderMap::new();
        for _ in 0..2 {
            twice.append(header::IF_MATCH, http::HeaderValue::from_static("\"a\""));
        }
        let mut opaque = HeaderMap::new();
        opaque.insert(
            header::IF_MATCH,
            http::HeaderValue::from_bytes(b"\"\xff\"").expect("obs-text"),
        );
        for headers in [twice, opaque] {
            let refused = if_match(&headers);
            assert!(
                matches!(refused, Err(ApiError::BadRequest(_))),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn require_if_match_accepts_weak_and_bare() {
        // The server emits the weak form; a client echoing either shape must
        // parse to the same `OBJECT_VERSION_ID`.
        let weak = require_if_match(&format!("W/\"{UID}\"")).expect("weak");
        let bare = require_if_match(&format!("\"{UID}\"")).expect("bare");
        assert_eq!(weak.value(), UID);
        assert_eq!(bare.value(), UID);
    }

    #[test]
    fn require_if_match_empty_is_bad_request() {
        let err = require_if_match("\"\"").expect_err("empty");
        assert!(matches!(err, ApiError::BadRequest(_)), "got {err:?}");
    }

    #[test]
    fn require_if_match_malformed_is_bad_request() {
        let err = require_if_match("W/\"not-a-version-id\"").expect_err("malformed");
        assert!(matches!(err, ApiError::BadRequest(_)), "got {err:?}");
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers several demographic operations declare word for word, each as a
//! response map an operation's `responses(...)` names.

/// A `uid_based_id` that is neither a UUID nor a version uid.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "The released cross-cutting trigger, verbatim: `400 Bad \
                   Request` \"is returned when the request could not be parsed \
                   or is invalid (e.g. malformed request URL syntax, missing \
                   required header or parameter, or syntactically invalid \
                   header, parameter or content)\" (ITS-REST \
                   `specifications/responses/400.yaml`). Here: a `uid_based_id` \
                   that is neither a HIER_OBJECT_ID (a UUID) nor a well-formed \
                   three-part OBJECT_VERSION_ID. A well-formed identifier that \
                   names nothing is `404`, not `400`."
)]
pub(super) struct MalformedTagTarget;

/// An `Accept` an `ITEM_TAG` list cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: an ITEM_TAG list is \
                   served as canonical `application/json` only. The canonical \
                   XML ITS defines no ITEM_TAG type, so an `application/xml` \
                   Accept — a member of the released `Accept_canonical` enum, \
                   stalled shape on this operation — is refused (`Resources.md` \
                   §\"XML Format\": \"If the service cannot fulfill this aspect \
                   of the request, it MUST respond with HTTP status code `406 \
                   Not Acceptable`\"). The released operation does not \
                   enumerate `406`; the MUST is cross-cutting."
)]
pub(super) struct TagListNotAcceptable;

/// A `versioned_object_uid` that names no party.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 404,
    description = "The released trigger, verbatim: `404 Not Found` \"is \
                   returned when, based on the request parameters, the server \
                   did not find a current representation of a target resource, \
                   or is not willing to disclose that one exists\" (ITS-REST \
                   `specifications/responses/404.yaml`)."
)]
pub(super) struct PartyNotFound;

/// An `Accept` a version of a party cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the VERSION is \
                   served as canonical JSON or as XML under the published \
                   `version` root, so any other `Accept` MUST be refused \
                   (`Resources.md` §\"XML Format\"). The released operation \
                   does not enumerate `406`; the MUST is cross-cutting."
)]
pub(super) struct PartyVersionNotAcceptable;

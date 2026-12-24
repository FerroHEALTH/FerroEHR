// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers several EHR-group operations declare word for word, each as a
//! response map an operation's `responses(...)` names.

/// A read of an object whose processing is restricted.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 403,
    description = "OUR OWN EXTENSION — no ITS-REST \
                  operation defines restriction of \
                  processing. Processing of the addressed \
                  object is restricted, so the server holds \
                  it in storage and serves nothing from it \
                  (GDPR Art. 18(2) leaves storage as the \
                  only processing a restriction admits). \
                  Distinct from an authorization refusal: \
                  the same caller with the same rights is \
                  refused until the restriction is lifted, \
                  and the body says so. The 401/403 rows of \
                  the access layer are unchanged."
)]
pub(super) struct RestrictedRead;

/// A write to an object, or an `EHR`, whose processing is restricted.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 403,
    description = "OUR OWN EXTENSION — no ITS-REST \
                  operation defines restriction of \
                  processing. The addressed object, or the \
                  whole EHR, is restricted, so the write is \
                  refused and the stored content stays \
                  exactly as it is (GDPR Art. 18(2) leaves \
                  storage as the only processing a \
                  restriction admits). Distinct from an \
                  authorization refusal, and from the 409 a \
                  non-modifiable EHR answers with. The \
                  401/403 rows of the access layer are \
                  unchanged."
)]
pub(super) struct RestrictedWrite;

/// An `Accept` an `EHR_STATUS` representation cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: \
                  the EHR_STATUS resource has only the \
                  canonical `application/json` / \
                  `application/xml` representations \
                  (`Resources.md` §\"XML Format\"/§\"JSON \
                  Format\": \"If the service cannot fulfill \
                  this aspect of the request, it MUST respond \
                  with HTTP status code `406 Not \
                  Acceptable`\"; the Simplified Formats are \
                  defined for templated COMPOSITION content \
                  only, and EHR_STATUS is not templated)."
)]
pub(super) struct EhrStatusNotAcceptable;

/// An `Accept` an `ITEM_TAG` list cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: \
                  an ITEM_TAG list is served as canonical \
                  `application/json` only. The canonical \
                  XML ITS defines no ITEM_TAG type, so an \
                  `application/xml` Accept — a member of \
                  the released `Accept_canonical` enum, \
                  stalled shape on this operation — is \
                  refused (`Resources.md` §\"XML Format\": \
                  \"If the service cannot fulfill this \
                  aspect of the request, it MUST respond \
                  with HTTP status code `406 Not \
                  Acceptable`\")."
)]
pub(super) struct TagListNotAcceptable;

/// A converted `FOLDER` tree that cannot be followed.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 422,
    description = "The request was well-formed and converted \
                  to a FOLDER tree, but the tree cannot be \
                  followed as a directory \
                  (`Requests_and_responses.md` §\"HTTP \
                  status codes\", the `422` row: \"The \
                  request was well-formed but was unable to \
                  be followed due to semantic errors\"). The \
                  shape rules are RM, checked at every node \
                  of the tree: `FOLDER.name` is mandatory \
                  and `archetype_node_id` mandatory and \
                  non-empty (LOCATABLE, RM common \
                  master03), and every `items` member must \
                  be an OBJECT_REF (`id` + `namespace` + \
                  `type`, and never an inline LOCATABLE) — \
                  \"Folder structures do not contain \
                  Compositions, only references to them\" \
                  (RM ehr master04 §Folders; RM common \
                  master05 §Overview types `FOLDER.items` \
                  `List<OBJECT_REF>`). A committal \
                  `change_type`/`lifecycle_state` that is \
                  not a member of its openEHR terminology \
                  group is `422` too. An `items` OBJECT_REF \
                  whose `namespace` claims this system \
                  (`local`, or the configured system id) \
                  must resolve to a versioned object in \
                  this EHR; an unresolvable one is `422` \
                  naming each dangling reference at its \
                  tree path — no released text constrains \
                  reference targets, so this is our own \
                  extension, and foreign-namespace \
                  references pass unchecked (BASE \
                  `object_ref.adoc`: targets \"may exist \
                  locally or be maintained outside the \
                  current namespace\")."
)]
pub(super) struct FolderTreeUnprocessable;

/// A tag list entry that breaks an `ITEM_TAG` rule.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 422,
    description = "The body is well-formed but an entry \
                  breaks an ITEM_TAG rule: a missing or \
                  empty `key`, a `key` with leading or \
                  trailing whitespace (RM `item_tag.adoc` \
                  __Inv_key_valid__: \"not key.is_empty \
                  and key.is_justified\"), or an EMPTY \
                  `value` (__Inv_value_valid__: \"value /= \
                  Void implies not value.is_empty\" — omit \
                  the member instead). The released \
                  operation declares only `400` for a bad \
                  request; answering `422` for these \
                  SEMANTIC failures follows \
                  `Requests_and_responses.md` §\"HTTP \
                  status codes\", the `422` row (\"The \
                  request was well-formed but was unable \
                  to be followed due to semantic errors\") \
                  and is OURS, adjudicated."
)]
pub(super) struct TagRuleBroken;

/// An `Accept` the answer to an EHR creation cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the EHR/EHR_STATUS \
                   resources have only the canonical `application/json` / \
                   `application/xml` representations (`Resources.md` §\"XML \
                   Format\"/§\"JSON Format\": an unfulfillable `Accept` MUST be \
                   `406`)."
)]
pub(super) struct EhrNotAcceptable;

/// An `EHR_STATUS` body in a format the operation does not read.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 415,
    description = "The request `Content-Type` is not a format this resource can \
                   process — notably a Simplified Format, which is defined only \
                   for templated COMPOSITION content (`Resources.md` \
                   §\"Simplified Formats\": \"If the service cannot process the \
                   request payload as the simplified format is not supported, \
                   it MUST respond with HTTP status code `415 Unsupported Media \
                   Type`\"; §\"XML Format\"/§\"JSON Format\" carry the same \
                   MUST for the canonical types)."
)]
pub(super) struct EhrStatusMediaTypeUnsupported;

/// An `EHR_STATUS` or a committal header that cannot be followed.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 422,
    description = "The request was well-formed but cannot be followed: the \
                   supplied EHR_STATUS is semantically invalid, or a committal \
                   `change_type`/`lifecycle_state` is not a member of its \
                   openEHR terminology group (§\"HTTP status codes\", the `422` \
                   row: \"The request was well-formed but was unable to be \
                   followed due to semantic errors\")."
)]
pub(super) struct EhrStatusUnprocessable;

/// An `ehr_id` or a `version_uid` that is no identifier of its kind.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` is not a UUID, or `version_uid` is not a \
                   well-formed OBJECT_VERSION_ID (`Requests_and_responses.md` \
                   §\"HTTP status codes\", the `400` row: \"malformed request \
                   syntax, syntactically invalid content\"). A syntactically \
                   valid but unknown id is `404`, not `400`."
)]
pub(super) struct MalformedVersionUid;

/// An `ehr_id` that is no UUID, or a `version_at_time` that is no date-time.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` is not a UUID, or `version_at_time` is not an \
                   extended ISO 8601 datetime (`Requests_and_responses.md` \
                   §\"HTTP status codes\", the `400` row: \"malformed request \
                   syntax, syntactically invalid content\")."
)]
pub(super) struct MalformedVersionAtTime;

/// An `ehr_id` that names no `EHR`.
#[derive(utoipa::IntoResponses)]
#[response(status = 404, description = "Unknown `ehr_id`.")]
pub(super) struct UnknownEhr;

/// An `ehr_id` that is no UUID.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` is not a UUID (`Requests_and_responses.md` §\"HTTP \
                   status codes\", the `400` row: \"malformed request syntax, \
                   syntactically invalid content\")."
)]
pub(super) struct MalformedEhrId;

/// An `Accept` a version of the `EHR_STATUS` cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the \
                   ORIGINAL_VERSION resource has only the canonical \
                   `application/json` / `application/xml` representations \
                   (`Resources.md` §\"XML Format\"/§\"JSON Format\": \"If the \
                   service cannot fulfill this aspect of the request, it MUST \
                   respond with HTTP status code `406 Not Acceptable`\"; the \
                   Simplified Formats are not defined for this resource)."
)]
pub(super) struct EhrStatusVersionNotAcceptable;

/// An `Accept` a `COMPOSITION` cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: a COMPOSITION is \
                   served as canonical `application/json` / `application/xml` \
                   or as `application/openehr.wt.flat+json` / \
                   `application/openehr.wt.structured+json` (`Resources.md` \
                   §\"XML Format\"/§\"JSON Format\"/§\"Simplified Formats\": \
                   \"If the service cannot fulfill this aspect of the request, \
                   it MUST respond with HTTP status code `406 Not \
                   Acceptable`\")."
)]
pub(super) struct CompositionNotAcceptable;

/// An `Accept` a version of a `COMPOSITION` cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the \
                   ORIGINAL_VERSION envelope has only the canonical \
                   `application/json` / `application/xml` representations \
                   (`Resources.md` §\"XML Format\"/§\"JSON Format\": an \
                   unfulfillable `Accept` MUST be `406`; the Simplified Formats \
                   describe the COMPOSITION content, not the VERSION envelope)."
)]
pub(super) struct CompositionVersionNotAcceptable;

/// An `Accept` the read of a directory cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the DIRECTORY \
                   resource has only the canonical `application/json` / \
                   `application/xml` representations (`Resources.md` §\"XML \
                   Format\"/§\"JSON Format\": \"If the service cannot fulfill \
                   this aspect of the request, it MUST respond with HTTP status \
                   code `406 Not Acceptable`\"; the Simplified Formats are \
                   defined for templated COMPOSITION content, and a FOLDER is \
                   not templated)."
)]
pub(super) struct ReadDirectoryNotAcceptable;

/// An `Accept` the answer to a directory write cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "The `Accept` header cannot be satisfied: the DIRECTORY \
                   resource has only the canonical `application/json` / \
                   `application/xml` representations (`Resources.md` §\"XML \
                   Format\"/§\"JSON Format\": an unfulfillable `Accept` MUST be \
                   `406`; the Simplified Formats are defined for templated \
                   COMPOSITION content, and a FOLDER is not templated)."
)]
pub(super) struct WrittenDirectoryNotAcceptable;

/// A `FOLDER` body in a format the operation does not read.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 415,
    description = "The request `Content-Type` is not one this resource can \
                   process — anything outside canonical JSON/XML, the \
                   Simplified Formats included (`Resources.md` §\"Simplified \
                   Formats\": \"If the service cannot process the request \
                   payload as the simplified format is not supported, it MUST \
                   respond with HTTP status code `415 Unsupported Media \
                   Type`\"; §\"XML Format\"/§\"JSON Format\" carry the same \
                   MUST for the canonical types). A FOLDER is not templated, so \
                   no simplified form of it exists."
)]
pub(super) struct DirectoryMediaTypeUnsupported;

/// An `ehr_id` or a `uid_based_id` that is no identifier of its kind.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` is not a UUID, or `uid_based_id` is neither a UUID \
                   nor a well-formed three-part OBJECT_VERSION_ID \
                   (`Requests_and_responses.md` §\"HTTP status codes\", the \
                   `400` row: \"malformed request syntax, syntactically invalid \
                   content\"). A well-formed identifier that names nothing is \
                   `404`, not `400`."
)]
pub(super) struct MalformedTagTarget;

/// A replaced tag list, answered without a body.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 204,
    description = "Applied, with no body — \"`204 No Content` is returned when \
                   the update operation was successful and the `Prefer` header \
                   is missing or is set to `return=minimal`\" \
                   (`responses/204_updated.yaml`). This is the DEFAULT branch. \
                   It carries no resource header of any kind — no `ETag`, no \
                   `Last-Modified`, no `Location` — only the \
                   `Preference-Applied` declaration.",
    headers(
        ("Preference-Applied" = String,
        description = "`return=minimal` — the applied preference."),
    )
)]
pub(super) struct TagsReplaced;

/// A malformed identifier, or a body that is no JSON array.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` or `uid_based_id` is malformed, or the body is not \
                   a JSON ARRAY / not parseable as JSON \
                   (`Requests_and_responses.md` §\"HTTP status codes\", the \
                   `400` row: \"malformed request syntax, syntactically invalid \
                   content\"). A well-formed array whose entries break an \
                   ITEM_TAG rule is `422`, not `400`."
)]
pub(super) struct MalformedTagList;

/// An `Accept` the replaced tag list cannot satisfy.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 406,
    description = "A `return=representation` request whose `Accept` cannot be \
                   satisfied: the ITEM_TAG list is served as canonical \
                   `application/json` only (the canonical XML ITS defines no \
                   ITEM_TAG type, so the released `Accept_canonical` enum's \
                   `application/xml` member is stalled shape here) — \
                   `Resources.md` §\"XML Format\": \"If the service cannot \
                   fulfill this aspect of the request, it MUST respond with \
                   HTTP status code `406 Not Acceptable`\". The default `204` \
                   branch returns no body and negotiates nothing."
)]
pub(super) struct StoredTagListNotAcceptable;

/// A tag list in a format the operation does not read.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 415,
    description = "The request `Content-Type` is not canonical JSON. The tag \
                   list has no XML and no Simplified-Format shape, so any other \
                   declared media type is refused (`Resources.md` §\"JSON \
                   Format\": \"If the service cannot process the request \
                   payload as JSON format, it MUST respond with HTTP status \
                   code `415 Unsupported Media Type`\"). An ABSENT \
                   `Content-Type` declares nothing and is accepted as JSON."
)]
pub(super) struct TagListMediaTypeUnsupported;

/// The tags under a key are deleted.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 204,
    description = "The tags under `key` were deleted from the addressed \
                   collection (`responses/204_deleted.yaml`). No body and no \
                   headers: an ITEM_TAG has no version and no uid, so there is \
                   nothing for an `ETag`/`Last-Modified` to carry, and §\"HTTP \
                   headers\" records that \"the `Location` response header was \
                   deprecated from responses of `DELETE` methods\". The \
                   released response text says \"(logically) deleted\", which \
                   is change-control vocabulary that cannot apply here — a tag \
                   is not change-controlled, so removal is plain: no deleted \
                   version is committed and the tag simply ceases to exist."
)]
pub(super) struct TagsDeleted;

/// An `ehr_id` or a `versioned_object_uid` that names nothing here.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 404,
    description = "Unknown `ehr_id`, or no VERSIONED_COMPOSITION with \
                   `versioned_object_uid` in this EHR."
)]
pub(super) struct UnknownVersionedComposition;

/// A tag address whose `ehr_id` or `uid_based_id` is no identifier of its kind.
#[derive(utoipa::IntoResponses)]
#[response(
    status = 400,
    description = "`ehr_id` is not a UUID, or `uid_based_id` is neither a UUID \
                   nor a well-formed three-part OBJECT_VERSION_ID \
                   (`Requests_and_responses.md` §\"HTTP status codes\", the \
                   `400` row)."
)]
pub(super) struct MalformedTagAddress;

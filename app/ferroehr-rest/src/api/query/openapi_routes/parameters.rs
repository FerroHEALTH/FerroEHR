// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The descriptions of the parameters several query operations take.

/// Describes `offset` on a `GET`.
pub(super) const OFFSET: &str = "\
    \"The row number in result-set to start result-set from (`0`-based), \
    default is `0`\" (ITS-REST `specifications/parameters/query/offset.yaml`). \
    A negative value is rejected `400`.";

/// Describes `ehr_id` where the query has a sibling form or a name.
pub(super) const EHR_SCOPE: &str = "\
    \"An optional parameter to execute the query within an EHR context\" \
    (ITS-REST `specifications/parameters/query/ehr_id_Query.yaml`); it \"MUST \
    NOT be supplied for 'population queries' and similar multi-patient \
    queries\" (`Request.md` §About the `ehr_id` parameter). May instead be the \
    `openehr-ehr-id` header (both only when they agree; a conflict is a \
    `400`). Malformed → `400`; well-formed but naming no EHR → `404`.";

/// Describes `offset` on a `POST`, whose body has it too.
pub(super) const OFFSET_BESIDE_BODY: &str = "\
    \"The row number in result-set to start result-set from (`0`-based), \
    default is `0`\" (ITS-REST `specifications/parameters/query/offset.yaml`). \
    Accepted here as well as in the body, because the released parameter list \
    covers \"all query execution requests\"; a value in both carriers must \
    agree or the request is a `400` (OUR OWN precedence handling).";

/// Describes `openehr-ehr-id` on the `GET` of a stored query.
pub(super) const EHR_SCOPE_HEADER: &str = "\
    The EHR scope in its header form: clients \"MAY supply it as a query \
    parameter `ehr_id` or alternatively as a request header named \
    `openehr-ehr-id`\" (`docs/query/Request.md` §About the `ehr_id` \
    parameter). The deprecated MixedCase spelling `openEHR-EHR-id` resolves \
    identically (`Requests_and_responses.md` §\"Deprecated headers\"; RFC 9110 \
    §5.1). Accepted alongside the `ehr_id` query parameter only when both name \
    the same EHR; a conflict is a `400` (no released text assigns a \
    precedence).";

/// Describes `openehr-ehr-id` on the `POST` of a stored query.
pub(super) const EHR_SCOPE_HEADER_BESIDE_BODY: &str = "\
    The EHR scope in its header form: clients \"MAY supply it as a query \
    parameter `ehr_id` or alternatively as a request header named \
    `openehr-ehr-id`\" (`docs/query/Request.md` §About the `ehr_id` parameter) \
    — the `Query` body has no `ehr_id` member. The deprecated MixedCase \
    spelling `openEHR-EHR-id` resolves identically \
    (`Requests_and_responses.md` §\"Deprecated headers\"; RFC 9110 §5.1). \
    Accepted alongside the `ehr_id` query parameter only when both name the \
    same EHR; a conflict is a `400` (no released text assigns a precedence).";

/// Describes `fetch` on the `POST` of a stored query, whose body has it too.
pub(super) const STORED_QUERY_FETCH_BESIDE_BODY: &str = "\
    \"Number of rows to fetch (the default depends on the implementation)\" \
    (ITS-REST `specifications/parameters/query/fetch.yaml`); it \"cannot be \
    combined with AQL-top\" (`Request.md` §Common Headers and Query \
    Parameters) — a `400` when the stored AQL uses the deprecated `TOP` \
    modifier. Its relation to AQL `LIMIT`/`OFFSET` is unlegislated; this \
    server composes the REST page OVER the AQL-shaped result set (OUR OWN \
    reading). Accepted here as well as in the body, with the same must-agree \
    rule as `offset`.";

/// Describes `qualified_query_name` beside a `version`.
pub(super) const QUERY_NAME_OF_VERSION: &str = "\
    \"The (fully qualified) name of the query to be executed, in a format of \
    `[{namespace}::]{query-name}`\" (ITS-REST \
    `specifications/parameters/path/qualified_query_name.yaml`); the optional \
    `namespace` \"should be in a form of a reverse domain name\" and \"the \
    `query-name` may include any combination of characters, matched by the \
    pattern `[a-zA-Z0-9_.-]`\", except that \"the `query-name` value must not \
    be `aql` (case-insensitive), as that is a reserved name\" \
    (`docs/query/Qualified_query_name.md`; SPECITS-46).";

# Problem types

Every error on FerroEHR's openEHR and extension routes is an RFC 9457
problem details document ([Content negotiation & errors](content-negotiation.md#error-responses)).
Its `type` is either `about:blank`, an error that means no more than its HTTP
status, or one of the FerroEHR types below. Each type's URI is this page at
the type's anchor, such as
`https://ferroehr.eu/docs/latest/using-the-api/problems.html#aql-invalid`.
The title is the same for every occurrence; the members marked "with
`Prefer: return=representation`" appear only when the request carries that
header.

## `aql-invalid`

**Status:** `400 Bad Request`. **Title:** The AQL query is not valid.

The AQL text does not parse, or the query engine refuses it (a construct
outside the supported AQL, a path it cannot type, a parameter it cannot bind).
Correct the query; `detail` says what was refused.

With `Prefer: return=representation`: `position`, `{"start": …, "end": …}`,
the byte range of the query text a parse refusal points at.

## `query-timeout`

**Status:** `408 Request Timeout`. **Title:** The query ran longer than the
server allows.

The query ran past `record.query.timeout` and the server aborted it. Narrow the
query (a tighter `WHERE`, a `LIMIT`, `fetch` and `offset`) or ask the operator
to raise the limit.

## `validation-failed`

**Status:** `422 Unprocessable Content`. **Title:** The content fails
validation.

The payload parsed but fails its template, the Reference Model, the
terminology, or the data-minimisation rules. Correct the content at each path.

With `Prefer: return=representation`: `errors`, one
`{"path": …, "detail": …}` per violation, keyed by the RM path of the
offending node.

A template upload (`POST /definition/template/adl1.4` and `…/adl2`) declares no
`422` in ITS-REST 1.1.0, so it answers the same refusal as an `about:blank`
**400**, with the same `detail` and `errors`.

## `content-invalid`

**Status:** `422 Unprocessable Content`. **Title:** The content cannot be
processed.

The payload is well-formed but cannot be processed, such as an archetype the
server cannot accept. `detail` names the rule. A template the server cannot
accept on upload is a **400**, as under `validation-failed`.

## `conflict`

**Status:** `409 Conflict`. **Title:** The request conflicts with the
resource's current state.

The resource already exists (an EHR for the subject, a composition with the
given id) or the write conflicts with a concurrent one. Read the resource and
decide whether to retry.

## `version-conflict`

**Status:** `412 Precondition Failed`. **Title:** The version named is not the
latest.

The `If-Match` header names a version other than the latest, so another write
came first. The `ETag` header carries the latest version; read it, merge, and
write again against it.

With `Prefer: return=representation`: `current_version`, the latest version,
the same value as the `ETag`.

## `unauthenticated`

**Status:** `401 Unauthorized`. **Title:** The request needs credentials.

The request carried no credentials, or credentials the server did not accept.
The `WWW-Authenticate` header says which scheme to use.

## `forbidden`

**Status:** `403 Forbidden`. **Title:** The caller may not perform this
operation.

The caller is authenticated, and the access policy (roles, SMART scopes, EHR
access, assurance level) refuses the operation. `detail` names the missing
grant. When the EHR's access directives or the access policy refuse, `detail`
starts with the refusal code (`refused-consent-denied`,
`refused-policy-denied`, `refused-consent-required`, `refused-sensitivity`,
`refused-confidentiality`,
`refused-no-care-relationship`, `refused-purpose-missing`,
`refused-not-subject`, `refused-not-represented`,
`refused-consent-reference-missing`, `refused-excluded`,
`refused-conflict`; see [Access directives](../security.md)). A
`refused-excluded` names neither the exclusion nor its reason.

With `Prefer: return=representation`: `refusal`, that code, and for
`refused-policy-denied` `legal_grounds`, the provisions the refusing
controller rules name, each as `{ "terminology", "code", "value" }`, when
they name any.

An operation that itself needs a role, such as an administrative one, is
refused with two more members under the same preference: `required_role`, the
role it needs as `authz.rbac.admin_role` names it, and `roles`, the caller's
own roles in upper case, empty when they hold none. Roles are compared without
regard to case. A refusal about a patient's record or a party carries neither.

A restriction or an
opt-out never answers `403`: the data read as absent (`404`), with nothing in
the body that names them.

## `processing-restricted`

**Status:** `403 Forbidden`. **Title:** Processing of this record is
restricted.

The record carries a restriction of processing (GDPR Art. 18), so the server
keeps it stored and refuses other processing until the restriction is lifted.

## `unavailable`

**Status:** `503 Service Unavailable`. **Title:** The server is temporarily
unavailable.

The server or its database is overloaded or draining. Retry after the
`Retry-After` header's delay.

## `access-refreshing`

**Status:** `503 Service Unavailable`. **Title:** The access state the
request is judged by is being refreshed.

An AQL query is judged by this replica's copy of the access settings. When
the store holds a newer revision than the copy, the server reads it again
and asks once more. If the store keeps moving past each fresh read for a
short bounded time, or the copy does not catch up, the server withholds the
answer instead of serving rows, a count or a page judged on the old state. Retry after the `Retry-After` header's delay. The
`aql_stale_access_total` counter counts these cases.

A read or a query that a care relationship admits is judged by this
replica's copy of the care relationships. When the store holds a newer
revision than the copy, the server reads the copy again and judges care
once more, so a care relationship or a care team membership that ended on
another instance never admits the request. If the copy does not catch up
within the same bounded time, the server refuses with this problem. The
`access_care_stale_total` counter counts these cases.

## `rate-limited`

**Status:** `429 Too Many Requests`. **Title:** The caller sent more requests
than its rate allows.

The caller passed `[server.caller_rate]`. Retry after the `Retry-After`
header's delay.

## `archive-invalid`

**Status:** `400 Bad Request`. **Title:** The archive cannot be loaded.

The archive at `file_sys_loc` that `POST /admin/load` reads is malformed: the
container (`archive.zip`, `archive.7z`), `manifest.json`, a segment or a blob
entry is absent, truncated or does not parse as an export archive, or the
manifest declares a logical format that names no export format. Export the
archive again, or repair the entry; `detail` names it.

With `Prefer: return=representation`: `archive`, `{"entry": …}` for the entry
that cannot be read or `{"format": …}` for the declared format.

## `search-unmapped`

**Status:** `400 Bad Request`. **Title:** The deployment maps no path for this
search.

[The patient list](../operations-admin-apis.md#the-patient-list) was searched by
a date of birth, and
[`[authz.party_binding.patient]`](../installation/config-authz.md#the-party-mapping)
does not say where a patient's `PERSON` holds it, or the name searched beside it. The server refuses the search,
since an empty answer would read as "no such patient". Search by the name
alone, the subject id or the EHR id, or map the path.

## `trc-patient-mismatch`

**Status:** `404 Not Found`. **Title:** No data for the patient of the
treatment relationship confirmation.

A MyHealth@EU contact point's request reaches beyond the patient its
treatment relationship confirmation names: another patient's EHR, an EHR this
server does not hold, a TRC patient no EHR belongs to, or a route that names
no EHR. Every case gets this one answer, so it never tells whether an EHR
exists (eHDSI XCA Profile 8.0.1 §4.2.1, §4.2.2). `detail` opens with the
agreement service's MyHealth@EU `*_NOT_FOUND` code, such as
`ERROR_PS_NOT_FOUND`, which the contact point answers as "No Data", and the
server records the request as a `refused-trc-patient-mismatch` security event
([Identity providers](../identity-providers.md#the-myhealtheu-contact-point-route)).

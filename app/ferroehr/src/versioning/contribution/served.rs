// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CONTRIBUTION as its read serves it with its references unresolved,
//! built from the store or from what a commit wrote. How it is built is our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 2): the CONTRIBUTION envelope carries \
              already-canonical fragments, whose versions may be resolved VERSION envelopes"
)]

use openehr_base::prelude::{HierObjectId, ObjectId, ObjectRef, ObjectRefData};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::versioning::attestation::AttestationParts;
use crate::versioning::audit::{AuditInput, change_type, decode_description, party_proxy};
use crate::versioning::object_version_id::{self, TreeId};

/// The canonical `AUDIT_DETAILS` of a stored CONTRIBUTION audit, as its read
/// serves it.
///
/// # Errors
/// [`ServiceError`] when a stored fragment of the audit does not decode.
pub(crate) fn stored_audit(
    audit: crate::storage::version_repo::contribution::ContributionAudit,
) -> Result<Value, ServiceError> {
    Ok(AuditInput {
        system_id: audit.system_id,
        change_type: audit.change_type,
        description: audit
            .description
            .as_ref()
            .map(decode_description)
            .transpose()?,
        server_description: false,
        committer: party_proxy(&audit.committer)?,
        attestation: audit
            .attestation
            .as_ref()
            .map(AttestationParts::decode)
            .transpose()?
            .map(Box::new),
    }
    .canonical(&audit.time_committed))
}

/// The `OBJECT_REF.namespace` a CONTRIBUTION lists its versions under: an
/// EHR's are `local`, the demographic tree's `demographic`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Namespace {
    /// A version in an EHR.
    Local,
    /// A party or relationship version of the demographic tree.
    Demographic,
}

impl Namespace {
    fn as_str(self) -> &'static str {
        match self {
            Namespace::Local => "local",
            Namespace::Demographic => "demographic",
        }
    }
}

/// The canonical `OBJECT_REF` a CONTRIBUTION lists for the version `tree` of
/// the object `vo_id` of `kind`, created at `creating_system_id`.
///
/// # Errors
/// [`ServiceError`] when the `OBJECT_VERSION_ID` cannot be formed.
pub(crate) fn version_ref(
    namespace: Namespace,
    kind: String,
    vo_id: VoId,
    creating_system_id: &str,
    tree: TreeId,
) -> Result<Value, ServiceError> {
    Ok(openehr_its::json::to_canonical_value(
        &ObjectRef::ObjectRef(ObjectRefData {
            namespace: namespace.as_str().to_owned(),
            r#type: kind,
            id: ObjectId::ObjectVersionId(object_version_id::version_id(
                vo_id,
                creating_system_id,
                tree,
            )?),
        }),
    ))
}

/// The CONTRIBUTION `contribution_id` over its canonical `audit` and
/// `versions`, as its read serves it and its commit answers it.
pub(crate) fn envelope(contribution_id: Uuid, audit: &Value, versions: &[Value]) -> Value {
    // NOTE: a JSON-literal envelope over already-canonical parts — `versions`
    // holds EITHER `OBJECT_REF`s OR whole resolved VERSION envelopes, which the
    // generated `Contribution.versions: Vec<ObjectRef>` cannot express.
    json!({
        "_type": "CONTRIBUTION",
        "uid": openehr_its::json::to_canonical_value(&HierObjectId::from(contribution_id)),
        "audit": audit,
        "versions": versions
    })
}

/// The CONTRIBUTION a stored commit is answered with: `read`, or `Null` when it
/// cannot be read back.
///
/// NOTE: ITS-REST overview, HTTP status codes, `201` is "The request has been fulfilled": the set is
/// stored, so a failed read of it leaves the representation out and never refuses the commit.
pub(crate) fn or_unread(read: Result<Value, ServiceError>) -> Value {
    read.unwrap_or_else(|error| {
        tracing::warn!(
            error = %crate::error::ErrorChain::new(&error),
            "a stored CONTRIBUTION is answered without its representation, which could not be read"
        );
        Value::Null
    })
}

/// The CONTRIBUTION `committed` as its read serves it without resolving its
/// references, built from what its commit wrote under `audit` in the EHR
/// `ehr_id` or, with `None`, the demographic tree: its uid, its audit as
/// stored and an `OBJECT_REF` of each version it wrote, in the read's object
/// order. `None` where the read could serve another list: a member it
/// attested or skipped as an identical re-send, a person's request under an
/// EHDS Art. 3(3) delay, two versions of one object, or in an EHR an object
/// the request did not judge as its own write, which the read judges
/// ([`crate::access_eval::condition::admits`]).
///
/// # Errors
/// [`ServiceError`] when a version's `OBJECT_VERSION_ID` cannot be formed.
pub(crate) fn written_contribution(
    ehr_id: Option<EhrId>,
    committed: &crate::versioning::change::CommittedContribution,
    audit: &AuditInput,
) -> Result<Option<Value>, ServiceError> {
    use crate::system_log::access_context::{access_delay_enforced, access_delay_enforced_on};
    // NOTE: EHDS Art. 3(3) (`docs/law/eu/ehds/text.html`), a version the delay withholds from
    // the person is left out of the read, which only the store knows.
    let withheld = ehr_id.map_or_else(access_delay_enforced, access_delay_enforced_on);
    let access = ehr_id.and(crate::access_eval::condition::current());
    if withheld
        || committed.versions.iter().any(|v| {
            v.skipped
                || v.change_type == change_type::ATTESTATION
                || access
                    .as_ref()
                    .is_some_and(|access| !access.written(v.vo_id.0))
        })
    {
        return Ok(None);
    }
    let mut written: Vec<_> = committed.versions.iter().collect();
    written.sort_unstable_by_key(|v| v.vo_id);
    if written
        .windows(2)
        .any(|w| w.first().map(|v| v.vo_id) == w.get(1).map(|v| v.vo_id))
    {
        return Ok(None);
    }
    let namespace = if ehr_id.is_some() {
        Namespace::Local
    } else {
        Namespace::Demographic
    };
    let mut versions = Vec::with_capacity(written.len());
    for v in written {
        versions.push(version_ref(
            namespace,
            v.kind.as_str().to_owned(),
            v.vo_id,
            &v.creating_system_id,
            v.tree,
        )?);
    }
    Ok(Some(envelope(
        committed.id,
        &audit.canonical(&committed.time_committed),
        &versions,
    )))
}

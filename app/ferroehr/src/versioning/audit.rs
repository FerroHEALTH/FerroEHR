// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `AUDIT_DETAILS` — the commit provenance every version and contribution
//! carries, and the `audit_change_type` terminology codes it is
//! coded from.
//!
//! Spec: RM common `master04-generic_package.adoc` §Audit Details
//! (`AUDIT_DETAILS` = `system_id`, `committer: PARTY_PROXY`, `time_committed`,
//! `change_type`, `description?`) and RM common
//! `master06-change_control_package.adoc` §Contributions (the change-type
//! group). The wire form of the change type is its **numeric group code**
//! (`AUDIT_DETAILS.Change_type_valid` requires `change_type.defining_code` to
//! be a member of the openEHR `audit_change_type` group, e.g. `"249"`, not the
//! rubric `"creation"`); the numeric code is stored, with the text a committer
//! stated beside it where that is not the English rubric the `openehr-term`
//! bundle gives (`crate::versioning::coded`).

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 2): the serialized version envelope is the \
              signed artifact (RM common master06 §Digital Signature) — re-encoding breaks \
              verification"
)]

use openehr_base::prelude::TerminologyId;
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData};
use openehr_rm::prelude::{
    Attestation, AuditDetails, AuditDetailsData, CodePhrase, DvCodedText, DvDateTime, DvText,
    DvTextData, PartyProxy,
};
use openehr_term::bundle::openehr;
use serde_json::Value;

use crate::error::{ServiceError, Violation};
use crate::storage::version_repo::stated::Stated;
use crate::versioning::attestation::AttestationParts;
use crate::versioning::coded::CHANGE_TYPE;

/// The openEHR internal terminology id (`Terminology_id_openehr`).
pub(crate) const OPENEHR: &str = "openehr";

/// The `audit_change_type` openEHR terminology group id.
const AUDIT_CHANGE_TYPE: &str = "audit_change_type";

/// The COMPLETE `audit_change_type` group (TERM 3.1.0
/// `openehr_terminology.xml` group `audit_change_type`; RM common master06
/// §Contributions), one named constant per member. Membership checks still go
/// through [`CHANGE_TYPE`] (the bundle is the authority); the constants
/// exist so no write path or compatibility rule ever spells a code as a bare
/// string literal.
pub(crate) mod change_type {
    /// `249|creation|` — first version of a versioned object.
    pub(crate) const CREATION: &str = "249";
    /// `250|amendment|` — a correcting content change to an existing object
    /// (a legal client choice on an update, alongside `251`).
    pub(crate) const AMENDMENT: &str = "250";
    /// `251|modification|` — a content change to an existing object.
    pub(crate) const MODIFICATION: &str = "251";
    /// `252|synthesis|` — a version synthesized from other sources.
    pub(crate) const SYNTHESIS: &str = "252";
    /// `253|unknown|` — provenance of the change is unknown.
    pub(crate) const UNKNOWN: &str = "253";
    /// `523|deleted|` — a logical deletion.
    pub(crate) const DELETED: &str = "523";
    /// `666|attestation|` — attaches an `ATTESTATION` to an existing
    /// `ORIGINAL_VERSION` (adds no new version — RM common master06
    /// §Contributions; the contribution path's `Action::Attest`).
    pub(crate) const ATTESTATION: &str = "666";
    /// `816|restoration|` — restores earlier content as a new version.
    pub(crate) const RESTORATION: &str = "816";
    /// `817|format conversion|` — the same content re-encoded in another
    /// format, committed as a new version.
    pub(crate) const FORMAT_CONVERSION: &str = "817";
}

/// The `audit_change_type` code an imported audit's `change_type` token names: the
/// code itself (`"249"`), or the one of a rubric (`"creation"`) an older system
/// wrote in its place.
///
/// An import keeps the original as it was written, so its token is read and never
/// replaced; a caller of this server states a code
/// ([`crate::versioning::coded::CHANGE_TYPE`]). `None` when the token names no
/// member of the group (`AUDIT_DETAILS.Change_type_valid`).
pub(crate) fn change_type_code(token: &str) -> Option<String> {
    let t = openehr();
    if t.is_valid_code("audit_change_type", token) {
        return Some(token.to_owned());
    }
    t.concepts_in_group(AUDIT_CHANGE_TYPE)
        .iter()
        .find(|c| c.rubric.eq_ignore_ascii_case(token))
        .map(|c| c.id.clone())
}

/// The effective `change_type` of a direct commit: the caller's supplied
/// token when it names a legal, operation-compatible `audit_change_type`
/// group member; the operation's default when the caller supplied none
/// (empty) or restated the default.
///
/// ITS-REST overview §"openehr-version and openehr-audit-details" lists
/// `change_type` among the attributes clients may supply and requires that
/// "whatever is provided it MUST be merged", so a legal divergent value such as
/// `250|amendment|` on an update is honoured. A direct create commits a first
/// version (`249` only), a direct delete a logical deletion (`523` only), and a
/// direct update `250`, `251` or `253`. The same section keeps `252`, `666`,
/// `816` and `817` for the CONTRIBUTION endpoint.
///
/// # Errors
/// [`ServiceError::Unprocessable`] — the token is not a member of the
/// `audit_change_type` group (`AUDIT_DETAILS.Change_type_valid`);
/// [`ServiceError::BadRequest`] — a group code that does not match the
/// operation or belongs to the CONTRIBUTION endpoint (a change-control
/// mismatch, not content validation — the same split the CONTRIBUTION path
/// draws).
fn merged_change_type(supplied: &str, operation: &str) -> Result<String, ServiceError> {
    if supplied.is_empty() || supplied == operation {
        return Ok(operation.to_owned());
    }
    let code = CHANGE_TYPE.member(supplied)?;
    if matches!(
        code,
        change_type::SYNTHESIS
            | change_type::ATTESTATION
            | change_type::RESTORATION
            | change_type::FORMAT_CONVERSION
    ) {
        return Err(ServiceError::precondition(format!(
            "change_type {code} is not applicable to a direct POST, PUT or DELETE: \
             commit the version through the CONTRIBUTION endpoint (ITS-REST \
             overview §\"openehr-version and openehr-audit-details\")"
        )));
    }
    let compatible = match operation {
        change_type::CREATION => code == change_type::CREATION,
        change_type::DELETED => code == change_type::DELETED,
        // NOTE: ITS-REST overview §"openehr-version and openehr-audit-details"
        // names `unknown` neither among the inapplicable codes nor as a
        // contradiction of the method, so an update may state it.
        _ => matches!(
            code,
            change_type::AMENDMENT | change_type::MODIFICATION | change_type::UNKNOWN
        ),
    };
    if compatible {
        Ok(code.to_owned())
    } else {
        Err(ServiceError::precondition(format!(
            "change_type {code} does not match the operation (its change type is \
             {operation}) — the modification type must match the operation \
             (RM change_control §Contributions; ITS-REST overview \
             §\"openehr-version and openehr-audit-details\")"
        )))
    }
}

/// The rubric (English display text) for an `audit_change_type` code; falls
/// back to the code itself if the code is unknown to the bundle. The single
/// code→rubric mapping every presentation surface uses (the by-uid
/// CONTRIBUTION rendering and the contribution-list extension) — consumers
/// never hardcode a rubric table (RM common master04 §Audit Details; the
/// `audit_change_type` group, TERM 3.1.0).
pub(crate) fn change_type_rubric(code: &str) -> String {
    openehr()
        .rubric(AUDIT_CHANGE_TYPE, code, "en")
        .unwrap_or(code)
        .to_owned()
}

/// What an audit row records about a committed change — the `AUDIT_DETAILS`
/// attributes the service owns at write time (RM common master04 §Audit
/// Details), plus the `ATTESTATION`-declared attributes when the commit audit
/// is of that subtype (master06 §Attestation: "`ORIGINAL_VERSION._commit_audit_`
/// is of type `ATTESTATION` rather than `AUDIT_DETAILS`").
///
/// This is the ONE commit-audit carrier: the write paths build it, storage
/// persists it ([`Self::row`]), and the read paths rebuild the served
/// `AUDIT_DETAILS` from it ([`Self::typed`] / [`Self::canonical`]) — so what a
/// client commits is what a reader gets back.
#[derive(Debug, Clone)]
pub(crate) struct AuditInput {
    /// `AUDIT_DETAILS.system_id` (1..1, non-empty — `System_id_valid`).
    pub(crate) system_id: String,
    /// The numeric `audit_change_type` group code (`249`/`251`/`523`/…) — never
    /// a rubric string (`AUDIT_DETAILS.Change_type_valid`).
    pub(crate) change_type: String,
    /// The text stated beside it, where it is not openEHR's rubric.
    pub(crate) change_type_text: Option<Stated>,
    /// `AUDIT_DETAILS.description` (0..1) as its RM value — whole, because the
    /// attribute's `DV_CODED_TEXT` subtype carries a `defining_code` a bare
    /// string would discard (RM common
    /// `UML/classes/org.openehr.rm.common.audit_details.adoc` §Attributes).
    pub(crate) description: Option<DvText>,
    /// Whether [`Self::description`] is one the server wrote, which names no
    /// record subject and so is stored in the audit's shared part (#6395).
    pub(crate) server_description: bool,
    /// The committer (`AUDIT_DETAILS.committer`, 1..1).
    pub(crate) committer: PartyProxy,
    /// Whether [`Self::committer`] is one the server wrote. One a client states can be
    /// the record subject or a relative, so it is not stored in the shared part (#8692).
    pub(crate) server_committer: bool,
    /// The `ATTESTATION`-declared attributes
    /// ([`crate::versioning::attestation::AttestationParts`]) when this commit
    /// audit is an `ATTESTATION`, else `None`. `ATTESTATION` is the only
    /// `AUDIT_DETAILS` subtype RM 1.2.0 declares, so presence IS the concrete
    /// class.
    ///
    /// Boxed: the rare case, and the widest, since it carries a
    /// `DV_MULTIMEDIA`.
    pub(crate) attestation: Option<Box<AttestationParts>>,
}

impl AuditInput {
    /// Builds the commit audit from the caller's `UPDATE_VERSION.audit`, merged
    /// with the server rules (ITS-REST overview §"openehr-version and
    /// openehr-audit-details"; RM common master06 §Committal and Audits).
    ///
    /// `change_type` is the caller's after [`merged_change_type`] validates it,
    /// else the operation's default; `description` and `system_id` are the
    /// caller's, else the server's; `committer` is the caller's `PARTY_PROXY` or
    /// the server's committer for a caller it knows
    /// ([`crate::versioning::committer::resolve`]). The audit is a plain
    /// `UPDATE_AUDIT` ([`plain_audit`]).
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] for a `change_type` outside the
    /// `audit_change_type` group (`AUDIT_DETAILS.Change_type_valid`), a
    /// stated empty `system_id` ([`validate_system_id`]) or a committer that
    /// breaks its own invariants; [`ServiceError::Restricted`] for a committer
    /// that is not the caller ([`check_committer`]);
    /// [`ServiceError::BadRequest`] for a group code that contradicts the
    /// operation (mirroring the CONTRIBUTION path's change-control mismatch,
    /// `versioning/contribution.rs`) or an `UPDATE_ATTESTATION` audit.
    pub(crate) fn from_update(
        update: &UpdateAudit,
        operation_change_type: &str,
        default_description: &'static str,
        fallback_system_id: &str,
    ) -> Result<Self, ServiceError> {
        let base = plain_audit(update, "commit_audit")?;
        let change_type = merged_change_type(
            &base.change_type.defining_code.code_string,
            operation_change_type,
        )?;
        // `UpdateAudit.yaml`: a `system_id` "When provided it will be validated;
        // when omitted the server sets its own value".
        let system_id = base
            .system_id
            .clone()
            .unwrap_or_else(|| fallback_system_id.to_owned());
        validate_system_id(&system_id)?;
        let (committer, server_committer) = check_committer(&base.committer)?;
        let stated = base
            .description
            .as_ref()
            .filter(|d| !text_value(d).is_empty())
            .cloned();
        Ok(Self {
            system_id,
            change_type_text: CHANGE_TYPE.stated(&change_type, &base.change_type),
            change_type,
            server_description: stated.is_none(),
            // The wire types `description` as `DV_TEXT`
            // (`schemas/common/UpdateAudit.yaml`), whose `DV_CODED_TEXT` subtype
            // substitutes for it, so it is kept WHOLE: reducing it to its
            // `value` would permanently drop a coded description's
            // `defining_code`.
            description: Some(stated.unwrap_or_else(|| dv_text(default_description))),
            committer,
            server_committer,
            attestation: None,
        })
    }

    /// Build a CONTRIBUTION commit audit (the CONTRIBUTION's own or a member's
    /// `commit_audit`) from its generated `UPDATE_AUDIT`, with the client's
    /// already-resolved numeric `audit_change_type` code.
    ///
    /// The `committer` and `description` are the ones the audit states, kept
    /// whole; an omitted `system_id` is `default_system_id` (this server's for
    /// the CONTRIBUTION audit, the CONTRIBUTION audit's for a member: RM common
    /// master06 §Committal and Audits). A stated one is kept as stated, so an
    /// empty one reaches [`validate_commit_audit`]'s `System_id_valid`.
    ///
    /// ITS-REST `schemas/common/UpdateAudit.yaml` leaves `additionalProperties`
    /// open (`schemas/common/ItemTag.yaml` closes its object with `false`), so a
    /// member it does not declare (`reason` or `is_pending` on a plain audit) is
    /// valid content that is not part of the audit.
    pub(crate) fn from_commit_audit(
        update: &UpdateAuditData,
        change_type: String,
        default_system_id: &str,
    ) -> Self {
        Self {
            system_id: update
                .system_id
                .clone()
                .unwrap_or_else(|| default_system_id.to_owned()),
            change_type_text: CHANGE_TYPE.stated(&change_type, &update.change_type),
            change_type,
            description: update.description.clone(),
            server_description: false,
            committer: update.committer.clone(),
            server_committer: false,
            attestation: None,
        }
    }

    /// The commit audit of a stored version-metadata row
    /// ([`StoredAudit::decode`]).
    ///
    /// # Errors
    /// As [`StoredAudit::decode`].
    pub(crate) fn from_meta(
        meta: &crate::storage::version_repo::meta::VersionMeta,
    ) -> Result<Self, ServiceError> {
        decoded(
            &meta.audit_system_id,
            (
                &meta.audit_change_type,
                meta.audit_change_type_text.as_ref(),
            ),
            meta.audit_description.as_ref(),
            &meta.audit_committer,
            meta.audit_attestation.as_ref(),
        )
    }

    /// Whether the change type states more than a code and a text, which is
    /// written after the audit's own row.
    pub(crate) fn states_whole(&self) -> bool {
        self.change_type_text
            .as_ref()
            .is_some_and(|stated| stated.whole.is_some())
    }

    /// The storage row this audit persists as, the jsonb members encoded
    /// once here: the system id, a server-written description and the
    /// server-written committer of a caller outside a patient context go to the
    /// shared part, which names no record subject; what a client states and a
    /// person's committer stay on the audit's own row, which an erasure deletes
    /// (#6395, #8692, GDPR Art. 17).
    pub(crate) fn row<'a>(
        &'a self,
        shares: &'a crate::storage::version_repo::audit_shared::AuditShares,
    ) -> crate::storage::version_repo::commit::AuditRow<'a> {
        let description = self
            .description
            .as_ref()
            .map(openehr_its::json::to_canonical_json);
        let committer = openehr_its::json::to_canonical_json(&self.committer);
        let (shared_description, description) = if self.server_description {
            (description, None)
        } else {
            (None, description)
        };
        let shared_committer = self.server_committer
            && matches!(self.committer, PartyProxy::PartyIdentified(_))
            && !crate::versioning::committer::inserts_for_the_person();
        let (shared_committer, committer) = if shared_committer {
            (Some(committer), None)
        } else {
            (None, Some(committer))
        };
        crate::storage::version_repo::commit::AuditRow {
            shares,
            shared: crate::storage::version_repo::audit_shared::SharedPart::new(
                &self.system_id,
                shared_committer,
                shared_description,
            ),
            change_type: &self.change_type,
            change_type_text: self.change_type_text.as_ref(),
            description,
            committer,
            attestation: self.attestation.as_ref().map(|parts| parts.fragment()),
        }
    }

    /// This commit audit as its typed RM value at the recorded commit instant:
    /// an [`AuditDetails::Attestation`] when the audit carries the
    /// `ATTESTATION`-declared attributes (RM common master06 §Attestation),
    /// else a plain [`AuditDetails::AuditDetails`]. `change_type` is the stored
    /// numeric `audit_change_type` group code; the `DV_CODED_TEXT` carries it as
    /// `defining_code.code_string` (`AUDIT_DETAILS.Change_type_valid`) with the
    /// text the committer stated, else the group rubric, as its `value`.
    pub(crate) fn typed(&self, time_committed: &jiff::Timestamp) -> AuditDetails {
        let system_id = self.system_id.clone();
        let time_committed = dv_date_time(time_committed);
        let change_type = CHANGE_TYPE.served(&self.change_type, self.change_type_text.as_ref());
        let description = self.description.clone();
        let committer = self.committer.clone();
        match &self.attestation {
            None => AuditDetails::AuditDetails(AuditDetailsData {
                system_id,
                time_committed,
                change_type,
                description: description.map(Box::new),
                committer: Box::new(committer),
            }),
            Some(parts) => AuditDetails::Attestation(Box::new(Attestation {
                system_id,
                time_committed,
                change_type,
                description: description.map(Box::new),
                committer: Box::new(committer),
                attested_view: parts.attested_view.clone().map(Box::new),
                proof: parts.proof.clone(),
                items: openehr_base::containers::present_nonempty(parts.items.clone()),
                reason: parts.reason.clone(),
                is_pending: parts.is_pending,
            })),
        }
    }

    /// The canonical-JSON form of [`Self::typed`], serialized through the
    /// native codec so the wire body carries `_type` first — `ATTESTATION` when
    /// the version was committed with one — and the BMM's own attribute order.
    pub(crate) fn canonical(&self, time_committed: &jiff::Timestamp) -> Value {
        openehr_its::json::to_canonical_value(&self.typed(time_committed))
    }
}

/// A commit audit as its stored columns hold it, decoded when a reader asks
/// for it: a read that serves the stored body alone never does.
#[derive(Debug, Clone)]
pub(crate) struct StoredAudit {
    /// `AUDIT_DETAILS.system_id`.
    pub(crate) system_id: String,
    /// The numeric `audit_change_type` group code.
    pub(crate) change_type: String,
    /// The text stated beside it, where it is not openEHR's rubric.
    pub(crate) change_type_text: Option<Stated>,
    /// The canonical `DV_TEXT` fragment of the description, when one was given.
    pub(crate) description: Option<Value>,
    /// The canonical `PARTY_PROXY` of the committer.
    pub(crate) committer: Value,
    /// The canonical fragment of the `ATTESTATION`-declared attributes.
    pub(crate) attestation: Option<Value>,
}

impl StoredAudit {
    /// The three jsonb columns decoded into the RM values they hold.
    ///
    /// # Errors
    /// [`ServiceError::Unprocessable`] when a stored fragment is not the RM
    /// value its column holds: the [`party_proxy`] and [`decode_description`]
    /// rejections, or the
    /// [`crate::versioning::attestation::AttestationParts::decode`] ones.
    pub(crate) fn decode(&self) -> Result<AuditInput, ServiceError> {
        decoded(
            &self.system_id,
            (&self.change_type, self.change_type_text.as_ref()),
            self.description.as_ref(),
            &self.committer,
            self.attestation.as_ref(),
        )
    }
}

/// The commit audit the stored audit columns hold.
fn decoded(
    system_id: &str,
    (change_type, change_type_text): (&str, Option<&Stated>),
    description: Option<&Value>,
    committer: &Value,
    attestation: Option<&Value>,
) -> Result<AuditInput, ServiceError> {
    Ok(AuditInput {
        system_id: system_id.to_owned(),
        change_type: change_type.to_owned(),
        change_type_text: change_type_text.cloned(),
        description: description.map(decode_description).transpose()?,
        server_description: false,
        committer: party_proxy(committer)?,
        server_committer: false,
        attestation: attestation
            .map(AttestationParts::decode)
            .transpose()?
            .map(Box::new),
    })
}

/// Decode a stored/wire `AUDIT_DETAILS.description` fragment into its RM type,
/// so a `DV_CODED_TEXT` description returns as one.
///
/// # Errors
/// [`ServiceError::Unprocessable`] when the value is not a canonical `DV_TEXT`
/// (RM common `UML/classes/org.openehr.rm.common.audit_details.adoc`
/// §Attributes).
pub(crate) fn decode_description(fragment: &Value) -> Result<DvText, ServiceError> {
    openehr_its::json::from_canonical_value::<DvText>(fragment).map_err(|e| {
        ServiceError::content_invalid(
            Violation::new("is not a canonical DV_TEXT")
                .with_path("AUDIT_DETAILS.description")
                .with_decode_failure(&e),
        )
    })
}

/// An openEHR-terminology `DV_CODED_TEXT`: the group `code` as
/// `defining_code.code_string` under the `openehr` terminology, with `rubric`
/// as its `value`, "the rubric of the complete term as provided by the
/// terminology service" (RM `data_types`
/// `UML/classes/org.openehr.rm.data_types.dv_coded_text.adoc` §Attributes).
/// The one shared constructor for the coded texts this module and its callers mint (`AUDIT_DETAILS.change_type`,
/// `ORIGINAL_VERSION.lifecycle_state`), so no site rebuilds the `CODE_PHRASE`
/// by hand.
pub(crate) fn openehr_coded_text(code: &str, rubric: String) -> DvCodedText {
    DvCodedText {
        value: rubric,
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: OPENEHR.to_owned(),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    }
}

/// A `DV_DATE_TIME` carrying an instant's ISO 8601 form — the shape
/// `AUDIT_DETAILS.time_committed` (1..1) takes.
pub(crate) fn dv_date_time(instant: &jiff::Timestamp) -> DvDateTime {
    DvDateTime {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        value: instant.to_string(),
    }
}

/// A plain `DV_TEXT` — the shape `AUDIT_DETAILS.description` (0..1) takes when
/// the caller supplied only a string.
pub(crate) fn dv_text(value: &str) -> DvText {
    DvText::DvText(DvTextData {
        value: value.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
    })
}

/// Decode a stored/assembled canonical `PARTY_PROXY` value into its RM type.
///
/// # Errors
/// [`ServiceError::Unprocessable`] when the value is not a canonical
/// `PARTY_PROXY` (`AUDIT_DETAILS.committer` is 1..1 — RM common
/// `UML/classes/org.openehr.rm.common.audit_details.adoc` §Attributes).
pub(crate) fn party_proxy(committer: &Value) -> Result<PartyProxy, ServiceError> {
    openehr_its::json::from_canonical_value::<PartyProxy>(committer).map_err(|e| {
        ServiceError::content_invalid(
            Violation::new("is not a canonical PARTY_PROXY")
                .with_path("AUDIT_DETAILS.committer")
                .with_decode_failure(&e),
        )
    })
}

/// The plain `UPDATE_AUDIT` of a commit audit, refusing the attestation
/// subtype.
///
/// ITS-REST `schemas/common/UpdateAudit.yaml` names what a server accepts for
/// an audit: "Clients SHOULD send `_type: \"UPDATE_AUDIT\"`. For
/// interoperability with existing implementations, servers SHOULD additionally
/// accept `_type: \"AUDIT_DETAILS\"` or an omitted `_type` for this attribute."
/// An attestation travels in its own member, `UpdateVersion.attestations[]`
/// (`schemas/ehr/UpdateVersion.yaml`, items `schemas/common/UpdateAttestation.yaml`),
/// as RM common master06 §Contributions states it: "a new `ATTESTATION` is
/// added to the attestations list of an existing `ORIGINAL_VERSION`".
///
/// # Errors
/// [`ServiceError::BadRequest`] when the audit is an `UPDATE_ATTESTATION`.
pub(crate) fn plain_audit<'a>(
    audit: &'a UpdateAudit,
    owner: &str,
) -> Result<&'a UpdateAuditData, ServiceError> {
    match audit {
        UpdateAudit::UpdateAudit(data) => Ok(data),
        UpdateAudit::UpdateAttestation(_) => Err(ServiceError::precondition(format!(
            "{owner} is an UPDATE_ATTESTATION: an audit is sent with _type UPDATE_AUDIT, \
             AUDIT_DETAILS or no _type (ITS-REST schemas/common/UpdateAudit.yaml), and an \
             attestation travels in versions[].attestations as UPDATE_ATTESTATION \
             (schemas/ehr/UpdateVersion.yaml)"
        ))),
    }
}

/// Refuses an empty `AUDIT_DETAILS.system_id`.
///
/// RM `UML/classes/org.openehr.rm.common.audit_details.adoc` §Invariants:
/// `System_id_valid: not system_id.is_empty`. A stated one is validated, never
/// replaced (ITS-REST `schemas/common/UpdateAudit.yaml`: "When provided it will
/// be validated; when omitted the server sets its own value").
///
/// NOTE: an empty string is schema-valid content that breaks an RM invariant,
/// the `422` row of ITS-REST `docs/overview/Requests_and_responses.md`
/// §HTTP status codes; a non-string `system_id` fails the schema and is `400`.
///
/// # Errors
/// [`ServiceError::Unprocessable`] naming `AUDIT_DETAILS.System_id_valid`.
pub(crate) fn validate_system_id(system_id: &str) -> Result<(), ServiceError> {
    if system_id.is_empty() {
        return Err(ServiceError::content_invalid(
            Violation::new("is mandatory and non-void")
                .with_path("AUDIT_DETAILS.system_id")
                .with_invariant("AUDIT_DETAILS.System_id_valid"),
        ));
    }
    Ok(())
}

/// Validate a client-supplied commit `AUDIT_DETAILS`' non-terminology RM
/// invariants before it is persisted (a CONTRIBUTION audit or a version
/// `commit_audit`).
///
/// `change_type` is validated separately ([`change_type_code`]).
///
/// # Errors
/// [`ServiceError::Restricted`] (`403`) for a committer that is not the caller
/// ([`check_committer`]); [`ServiceError::Unprocessable`] when either enforced
/// invariant fails:
///
/// - `AUDIT_DETAILS.System_id_valid`: `not system_id.is_empty` (RM
///   `UML/classes/org.openehr.rm.common.audit_details.adoc` §Invariants).
///   Unguarded, an empty client-supplied `system_id` reaches the DB
///   `System_id_valid` CHECK and surfaces as a `500` where a validation failure
///   belongs at `422`.
/// - the committer `PARTY_PROXY`'s own `PARTY_IDENTIFIED`/`PARTY_RELATED`
///   invariants `Basic_validity` and `Name_valid`, plus `Relationship_valid` for
///   `PARTY_RELATED` (the §Invariants sections of
///   `org.openehr.rm.common.party_identified.adoc` and `…party_related.adoc`).
///   A PARTY appearing as content is validated by the RM-invariant pass, but the
///   audit committer is stored verbatim, so it is checked here.
pub(crate) fn validate_commit_audit(audit: &mut AuditInput) -> Result<(), ServiceError> {
    validate_system_id(&audit.system_id)?;
    if let Some(description) = &audit.description {
        refuse_invalid(description, "DV_TEXT", "AUDIT_DETAILS.description")?;
    }
    (audit.committer, audit.server_committer) = check_committer(&audit.committer)?;
    Ok(())
}

/// The one committer check every write path runs: the committer's own RM
/// invariants ([`validate_committer`]), then the committer the commit records
/// for it ([`crate::versioning::committer::resolve`]), which it returns.
///
/// # Errors
/// [`ServiceError::Unprocessable`] for a committer that breaks its invariants;
/// [`ServiceError::Restricted`] (`403`) for one the server can show is not
/// the caller.
pub(crate) fn check_committer(committer: &PartyProxy) -> Result<(PartyProxy, bool), ServiceError> {
    validate_committer(committer)?;
    crate::versioning::committer::resolve(committer)
}

/// Run the committer `PARTY_PROXY`'s OWN RM class invariants + terminology
/// bindings — `PARTY_IDENTIFIED.Basic_validity` / `.Name_valid`
/// (`RM/docs/UML/classes/org.openehr.rm.common.party_identified.adoc`
/// §Invariants), `PARTY_RELATED.Relationship_valid`
/// (`…org.openehr.rm.common.party_related.adoc` §Invariants), and the
/// structural conformance of the concrete `PARTY_PROXY` subtype.
///
/// # Errors
/// [`ServiceError::Unprocessable`] carrying the dispatcher's violations.
pub(crate) fn validate_committer(committer: &PartyProxy) -> Result<(), ServiceError> {
    refuse_invalid(committer, "PARTY_PROXY", "AUDIT_DETAILS.committer")
}

/// Refuses an attribute of a commit audit, `value` at `path`, that breaks an
/// invariant of its class `rm_type` or of what it holds.
///
/// The typed value goes through
/// [`openehr_rm::v1_2::validate::tree::validate_node`] (#6038) and what it
/// holds through [`openehr_rm::v1_2::validate::tree::validate_below`] (#6044),
/// each violation under its path from `value`. A commit audit is written
/// to its own row and never walked by the content pass, so without this call
/// the attribute would reach storage unvalidated.
///
/// # Errors
/// [`ServiceError::Unprocessable`] carrying the dispatcher's violations.
pub(crate) fn refuse_invalid<T: openehr_rm::v1_2::validate::tree::Walk>(
    value: &T,
    rm_type: &str,
    path: &'static str,
) -> Result<(), ServiceError> {
    let mut violations = openehr_rm::v1_2::validate::tree::validate_node(value);
    violations.extend(
        openehr_rm::v1_2::validate::tree::validate_below(value)
            .into_iter()
            .map(|below| {
                openehr_base::validate::InvariantViolation::at(
                    below.path.trim_start_matches('/'),
                    below.message,
                )
            }),
    );
    if violations.is_empty() {
        return Ok(());
    }
    // The dispatcher's own `InvariantViolation`s travel on as DATA — the
    // service never flattens them into a sentence here.
    Err(ServiceError::content_invalid(
        Violation::new(format!("is not a valid {rm_type}"))
            .with_path(path)
            .with_causes(violations),
    ))
}

/// The `UPDATE_AUDIT`-declared attributes of a commit audit, whichever
/// concrete form the wire carried.
#[derive(Debug)]
pub struct AuditBase<'a> {
    /// `AUDIT_DETAILS.change_type` (1..1), coded from the openEHR *audit
    /// change type* group (`AUDIT_DETAILS.Change_type_valid` — enforced at the
    /// service boundary against `openehr-term`, not by the type).
    pub change_type: &'a DvCodedText,
    /// `AUDIT_DETAILS.description` (0..1).
    pub description: Option<&'a DvText>,
    /// `AUDIT_DETAILS.committer` (1..1).
    pub committer: &'a PartyProxy,
    /// `AUDIT_DETAILS.system_id`, when the client supplied one. ITS-REST
    /// overview §"openehr-version and openehr-audit-details": "clients MAY
    /// supply values for the `AUDIT_DETAILS` attributes … and `system_id`";
    /// when absent "the server MUST set it to its own configured system
    /// identifier". The server default is asserted at the versioning seam.
    pub system_id: Option<&'a str>,
}

/// The mutable twin of [`AuditBase`] — what the committal-header merge writes
/// through.
#[derive(Debug)]
pub struct AuditBaseMut<'a> {
    /// `AUDIT_DETAILS.change_type` (1..1).
    pub change_type: &'a mut DvCodedText,
    /// `AUDIT_DETAILS.description` (0..1).
    pub description: &'a mut Option<DvText>,
    /// `AUDIT_DETAILS.committer` (1..1).
    pub committer: &'a mut PartyProxy,
    /// `AUDIT_DETAILS.system_id` (0..1 on the wire).
    pub system_id: &'a mut Option<String>,
}

/// Borrow the inherited `UPDATE_AUDIT` attributes of a commit audit.
#[must_use]
pub fn audit_base(audit: &UpdateAudit) -> AuditBase<'_> {
    match audit {
        UpdateAudit::UpdateAudit(a) => AuditBase {
            change_type: &a.change_type,
            description: a.description.as_ref(),
            committer: &a.committer,
            system_id: a.system_id.as_deref(),
        },
        UpdateAudit::UpdateAttestation(a) => AuditBase {
            change_type: &a.change_type,
            description: a.description.as_ref(),
            committer: &a.committer,
            system_id: a.system_id.as_deref(),
        },
    }
}

/// Borrow the inherited `UPDATE_AUDIT` attributes of a commit audit mutably.
#[must_use]
pub fn audit_base_mut(audit: &mut UpdateAudit) -> AuditBaseMut<'_> {
    match audit {
        UpdateAudit::UpdateAudit(a) => AuditBaseMut {
            change_type: &mut a.change_type,
            description: &mut a.description,
            committer: &mut a.committer,
            system_id: &mut a.system_id,
        },
        UpdateAudit::UpdateAttestation(a) => AuditBaseMut {
            change_type: &mut a.change_type,
            description: &mut a.description,
            committer: &mut a.committer,
            system_id: &mut a.system_id,
        },
    }
}

/// Returns the displayable `value` of a `DV_TEXT`, in whichever concrete form.
///
/// `DV_CODED_TEXT` declares the same attribute as "the rubric of the complete
/// term" (RM `data_types`
/// `UML/classes/org.openehr.rm.data_types.dv_coded_text.adoc`).
#[must_use]
pub fn text_value(text: &DvText) -> &str {
    match text {
        DvText::DvText(t) => &t.value,
        DvText::DvCodedText(t) => &t.value,
    }
}

#[cfg(test)]
mod tests;

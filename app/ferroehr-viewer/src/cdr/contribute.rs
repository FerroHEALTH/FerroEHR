// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The commit of several changes of a record as one `CONTRIBUTION`.
//!
//! ITS-REST 1.1.0 EHR API: `POST {api}ehr/{ehr_id}/contribution` takes a
//! `NewContribution`, its versions and its audit, and commits all of them or
//! none. The body is canonical JSON: the Simplified Formats form of it names
//! one template for every version and carries compositions alone
//! (ITS-REST 1.1.0 overview, "Simplified Formats"), so a FLAT document is
//! built into its `COMPOSITION` here first.

use http::{Method, StatusCode};
use openehr_base::containers::NonEmptyVec;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::common::{UpdateAudit, UpdateAuditData, UpdateVersion};
use openehr_its::rest::generated::ehr::{NewContribution, Versionable};
use openehr_rm::v1_2::common::generic::party_identified::{PartyIdentified, PartyIdentifiedData};
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use openehr_rm::v1_2::composition::composition::Composition;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_sdt::flat::convert::submitted_rm_from_tree;
use openehr_sdt::flat::sim::flat::parse_flat_text;
use openehr_sdt::flat::webtemplate::model::WebTemplate;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};
use uuid::Uuid;

use crate::cdr::compose::FlatDocument;
use crate::cdr::composition::VersionUid;
use crate::cdr::{Cdr, CdrError, Credential};

/// The provider a user signs in at, by its issuer identifier; `None` when
/// the viewer has none.
#[derive(Debug, Clone)]
pub struct Provider(pub Option<String>);

/// Who commits, as the audit of a contribution states them.
///
/// ITS-REST 1.1.0 requires `UPDATE_AUDIT.committer`; the CDR judges it
/// against the caller and records its own.
#[derive(Clone, PartialEq, Eq)]
pub enum Committer {
    /// The login of a user of the provider.
    Login {
        /// The provider's issuer identifier, the access token's `iss`.
        issuer: String,
        /// The user's `sub` at that issuer.
        subject: String,
    },
    /// The user name of a CDR account.
    Account(String),
}

impl Committer {
    /// Whether the CDR recorded this user as `committer`.
    ///
    /// The CDR's committer of a login carries it as a `DV_IDENTIFIER` under
    /// the token issuer, and that of an account one of type `basic` under
    /// its own (the CDR's own design). One that carries neither is not known
    /// to be this user.
    #[must_use]
    pub fn is(&self, committer: &PartyProxy) -> bool {
        let identifiers = match committer {
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => {
                party.identifiers.as_ref()
            }
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(party)) => {
                party.identifiers.as_ref()
            }
            PartyProxy::PartySelf(_) => None,
        };
        identifiers.is_some_and(|held| {
            held.iter().any(|identifier| match self {
                Self::Login { issuer, subject } => {
                    identifier.issuer.as_ref() == Some(issuer) && identifier.id == *subject
                }
                Self::Account(name) => {
                    identifier.r#type.as_deref() == Some("basic") && identifier.id == *name
                }
            })
        })
    }
}

impl std::fmt::Debug for Committer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Login { .. } => "Login",
            Self::Account(_) => "Account",
        })
    }
}

impl Committer {
    /// Whether the CDR has to say who this user is before a contribution can name
    /// them: it knows an account that is bound to a `PERSON` by the name of that
    /// `PERSON`, and refuses the account's own name beside it.
    #[must_use]
    pub const fn is_account(&self) -> bool {
        matches!(self, Self::Account(_))
    }

    /// The committer a contribution states: for a login its identifier, which the
    /// CDR replaces by whom it knows, and for an account the party `known` to the
    /// CDR ([`Cdr::known`]), else the account's name.
    #[must_use]
    pub fn stated(&self, known: Option<PartyProxy>) -> PartyProxy {
        let (name, identifiers) = match (self, known) {
            (Self::Account(_), Some(party)) => return party,
            (Self::Login { issuer, subject }, _) => (
                None,
                Some(NonEmptyVec::of(DvIdentifier {
                    issuer: Some(issuer.clone()),
                    assigner: None,
                    id: subject.clone(),
                    r#type: None,
                })),
            ),
            (Self::Account(name), None) => (Some(name.clone()), None),
        };
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(PartyIdentifiedData {
            external_ref: None,
            name,
            identifiers,
        }))
    }
}

/// One version of a contribution.
#[derive(Clone)]
pub struct Change<T = Versionable> {
    /// The kind of change, its version's audit change type.
    pub kind: AuditChangeType,
    /// The version it replaces, `None` for an object's first version.
    pub replaces: Option<VersionUid>,
    /// The lifecycle state the version is committed in.
    pub state: VersionLifecycleState,
    /// The version's content, `None` for a deletion.
    pub data: Option<T>,
}

impl<T> std::fmt::Debug for Change<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Change")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The audit every version of a contribution shares.
#[derive(Clone)]
pub struct Audit {
    /// Who commits ([`Committer::stated`]).
    pub committer: PartyProxy,
    /// The change type of the contribution itself.
    pub kind: AuditChangeType,
    /// Why the record changes, when the user is asked.
    pub description: Option<String>,
}

impl std::fmt::Debug for Audit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audit")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The coded text of the openEHR terminology's concept `code` (RM 1.2.0
/// `DV_CODED_TEXT`).
fn coded(code: &str, rubric: &str) -> DvCodedText {
    DvCodedText {
        value: rubric.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: String::from("openehr"),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    }
}

impl Audit {
    /// The `UPDATE_AUDIT` of a change of `kind` (ITS-REST 1.1.0
    /// `UpdateAudit`); the CDR sets the commit time and the system.
    fn of(&self, kind: AuditChangeType) -> UpdateAudit {
        UpdateAudit::UpdateAudit(UpdateAuditData {
            _type: Some(String::from("UPDATE_AUDIT")),
            system_id: None,
            change_type: coded(kind.code(), kind.rubric()),
            description: self.description.clone().map(|value| {
                DvText::DvText(DvTextData {
                    value,
                    hyperlink: None,
                    formatting: None,
                    mappings: None,
                    language: None,
                    encoding: None,
                })
            }),
            committer: self.committer.clone(),
            additional_properties: std::collections::BTreeMap::new(),
        })
    }

    /// The contribution that commits `changes`, each a version in its own
    /// lifecycle state with the contribution's description in its audit
    /// (RM 1.2.0 common, "Change Control Package").
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a replaced version whose id is no
    /// `OBJECT_VERSION_ID`.
    pub fn contribution<T>(&self, changes: Vec<Change<T>>) -> Result<NewContribution<T>, CdrError> {
        let versions = changes
            .into_iter()
            .map(|change| {
                let preceding_version_uid = change
                    .replaces
                    .map(|uid| ObjectVersionId::new(uid.to_string()))
                    .transpose()
                    .map_err(|_no_version_id| CdrError::Shape)?;
                Ok(UpdateVersion {
                    preceding_version_uid,
                    signature: None,
                    lifecycle_state: coded(change.state.code(), change.state.rubric()),
                    attestations: None,
                    data: change.data,
                    commit_audit: self.of(change.kind),
                    additional_properties: std::collections::BTreeMap::new(),
                })
            })
            .collect::<Result<_, CdrError>>()?;
        Ok(NewContribution {
            uid: None,
            versions,
            audit: self.of(self.kind),
            additional_properties: std::collections::BTreeMap::new(),
        })
    }
}

/// Why a FLAT document is no composition of its template. It names no key
/// and no value, so it is safe in a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the template refuses the document")]
pub struct Unbuilt;

/// The `COMPOSITION` the FLAT document `document` of the template `template`
/// gives, with `now` as the time a value the document leaves out takes
/// (Simplified Formats `master04`, "Validation").
///
/// # Errors
/// Returns [`Unbuilt`] for a document the template refuses.
pub fn composition(
    document: &FlatDocument,
    template: &WebTemplate,
    now: jiff::Timestamp,
) -> Result<Composition, Unbuilt> {
    let text = serde_json::to_vec(document).map_err(|_unwritten| Unbuilt)?;
    let tree = parse_flat_text(&text)
        .map_err(|_no_object| Unbuilt)?
        .map_err(|_refused_key| Unbuilt)?;
    submitted_rm_from_tree(&tree, template, &now.to_string()).map_err(|_refused| Unbuilt)
}

/// What `send`, a commit that names the version it replaces, answers: it is
/// sent once more when its answer was lost.
///
/// # Errors
/// Those of `send`.
pub(super) async fn sent_again<F>(send: impl Fn() -> F) -> Result<(), CdrError>
where
    F: Future<Output = Result<(), CdrError>>,
{
    match send().await {
        // NOTE: RFC 9110 §9.2.2: a client may repeat a request it knows to be idempotent;
        // a version that names the one it replaces is committed once.
        Err(CdrError::Call { source }) if source.is_retryable() => send().await,
        answer => answer,
    }
}

impl Cdr {
    /// Commits `contribution` to the EHR `ehr_id`
    /// (`POST {api}ehr/{ehr_id}/contribution`, `Prefer: return=representation`,
    /// without which a refusal does not say which version it is of).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `412` of a replaced version that is no longer the latest and the
    /// `422` of content a template refuses, and the errors of the call. The
    /// CDR then committed none of the versions.
    pub async fn commit_contribution<T: serde::Serialize + Sync>(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        contribution: &NewContribution<T>,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, format!("/ehr/{ehr_id}/contribution"));
        request
            .header("Prefer", "return=representation")
            .and_then(|()| request.json_body(contribution, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::CREATED)
            .await
            .map(drop)
    }
}

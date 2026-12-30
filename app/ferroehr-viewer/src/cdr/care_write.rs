// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a care relationship to a record's subject, and the care roles one
//! may take.
//!
//! Each write is one version of an `under_care_of` `PARTY_RELATIONSHIP`,
//! committed with the released `POST {api}demographic/contribution` (ITS-REST
//! 1.1.0 Demographic API; draft access control package, ITS-REST Resources,
//! Care Relationships). The `source` is the `PERSON` the record's subject is.
//! The node ids are those of the archetype FerroEHR ships for it.
//!
//! The care roles are the members of the value set the access policy binds
//! for `care_role`, else of HL7's own value set of `HL7_ParticipationType`
//! (the same package, Terminology, Value Sets), as the site's terminology
//! server expands it (`crate::terminology`). The viewer holds no list of its
//! own.

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::common::archetyped::archetyped::Archetyped;
use openehr_rm::v1_2::data_structures::item_structure::item_structure::ItemStructure;
use openehr_rm::v1_2::data_structures::item_structure::item_tree::ItemTree;
use openehr_rm::v1_2::data_structures::representation::element::Element;
use openehr_rm::v1_2::data_structures::representation::item::Item;
use openehr_rm::v1_2::data_types::basic::data_value::DataValue;
use openehr_rm::v1_2::data_types::basic::dv_identifier::DvIdentifier;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::data_types::text::code_phrase::CodePhrase;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_term::codes::{AuditChangeType, VersionLifecycleState};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::contribute::{Audit, Change, Committer};
use crate::cdr::parties::PartyKind;
use crate::cdr::{Cdr, CdrError, Credential, decode, detailed};

/// The archetype FerroEHR ships for a care relationship.
const ARCHETYPE: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.under_care_of.v2";

/// The version of [`ARCHETYPE`] a relationship is valid against.
const TEMPLATE: &str = "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.under_care_of.v2.0.0";

/// The terminology of the codes that name a relationship and its elements.
pub(crate) const ACCESS: &str = "openehr_access";

/// The namespace of the CDR's own parties.
const DEMOGRAPHIC: &str = "demographic";

/// The code system of a care role the access policy binds no value set for.
pub const PARTICIPATION: &str = "HL7_ParticipationType";

/// HL7's value set of every code of [`PARTICIPATION`].
const PARTICIPATION_SET: &str = "http://terminology.hl7.org/ValueSet/v3-ParticipationType";

/// A care role: its text, its code and the code's terminology.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CareRole {
    /// The term's text.
    pub text: String,
    /// The code.
    pub code: String,
    /// The terminology the code is from.
    pub terminology: String,
}

/// A care relationship to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCare {
    /// The carer's party.
    pub carer: Uuid,
    /// The carer's class.
    pub kind: PartyKind,
    /// The care role.
    pub role: CareRole,
    /// The `ORGANISATION` in whose care the relationship is.
    pub provider: Uuid,
    /// The first day.
    pub from: Date,
    /// The last day, open when `None`.
    pub until: Option<Date>,
}

/// The coded text `text` of `code` in `terminology`.
pub(crate) fn coded(text: &str, code: &str, terminology: &str) -> DvText {
    DvText::DvCodedText(DvCodedText {
        value: text.to_owned(),
        hyperlink: None,
        formatting: None,
        mappings: None,
        language: None,
        encoding: None,
        defining_code: CodePhrase {
            terminology_id: TerminologyId {
                value: terminology.to_owned(),
            },
            code_string: code.to_owned(),
            preferred_term: None,
        },
    })
}

/// What says that a relationship is of `archetype`, valid against its version
/// `template`.
pub(crate) fn archetyped(archetype: &str, template: &str) -> Archetyped {
    Archetyped {
        archetype_id: ArchetypeId {
            value: archetype.to_owned(),
        },
        template_id: Some(TemplateId {
            value: template.to_owned(),
        }),
        rm_version: String::from("1.2.0"),
    }
}

/// The element at `node` named by the access terminology's `code`.
fn element(node: &str, code: &str, value: DataValue) -> Item {
    Item::Element(Box::new(Element {
        name: coded(code, code, ACCESS),
        archetype_node_id: node.to_owned(),
        uid: None,
        links: None,
        archetype_details: None,
        feeder_audit: None,
        null_flavour: None,
        value: Some(Box::new(value)),
        null_reason: None,
    }))
}

/// The `DV_DATE` of `day`.
pub(crate) fn day(day: Date) -> DvDate {
    DvDate {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        value: day.to_string(),
    }
}

impl NewCare {
    /// The relationship, with the `PERSON` `source` as its subject.
    fn of(&self, source: Uuid) -> PartyRelationship {
        let role = coded(&self.role.text, &self.role.code, &self.role.terminology);
        // NOTE: draft access control package, Care Relationships: a provider is named by its
        // reference, the issuer its namespace, the id its id and the type ORGANISATION.
        let provider = DvIdentifier {
            issuer: Some(DEMOGRAPHIC.to_owned()),
            assigner: None,
            id: self.provider.to_string(),
            r#type: Some(PartyKind::Organisation.class().to_owned()),
        };
        let party = |kind: PartyKind, id: Uuid| PartyRef {
            namespace: DEMOGRAPHIC.to_owned(),
            r#type: kind.class().to_owned(),
            id: ObjectId::HierObjectId(HierObjectId::from(id)),
        };
        PartyRelationship {
            name: coded("under_care_of", "under_care_of", ACCESS),
            archetype_node_id: ARCHETYPE.to_owned(),
            uid: None,
            links: None,
            archetype_details: Some(Box::new(archetyped(ARCHETYPE, TEMPLATE))),
            feeder_audit: None,
            details: Some(ItemStructure::ItemTree(Box::new(ItemTree {
                name: DvText::DvText(DvTextData {
                    value: String::from("details"),
                    hyperlink: None,
                    formatting: None,
                    mappings: None,
                    language: None,
                    encoding: None,
                }),
                archetype_node_id: String::from("id2"),
                uid: None,
                links: None,
                archetype_details: None,
                feeder_audit: None,
                items: Some(vec![
                    element("id3", "care_role", DataValue::DvText(role)),
                    element("id5", "provider", DataValue::DvIdentifier(provider)),
                ]),
            }))),
            source: party(PartyKind::Person, source),
            target: party(self.kind, self.carer),
            time_validity: Some(Box::new(DvInterval {
                lower: Some(day(self.from)),
                upper: self.until.map(day),
                lower_unbounded: false,
                upper_unbounded: self.until.is_none(),
                lower_included: true,
                upper_included: self.until.is_some(),
            })),
        }
    }
}

/// The value set a coded attribute of the access policy is bound to, as
/// much of `ACCESS_POLICY` as the viewer reads here.
#[derive(Deserialize)]
struct Policy {
    #[serde(default)]
    value_sets: Vec<Bound>,
    relationship_grace: Option<Grace>,
}

/// The value of the `DV_DURATION` access outlasts a care relationship by.
#[derive(Deserialize)]
struct Grace {
    value: String,
}

/// One `ACCESS_VALUE_SET` of the policy.
#[derive(Deserialize)]
struct Bound {
    binding: DvCodedText,
    value_set: Uri,
}

/// The value of a `DV_URI`.
#[derive(Deserialize)]
struct Uri {
    value: String,
}

impl Cdr {
    /// Adds `care` to the `PERSON` `source`, the record's subject.
    ///
    /// # Errors
    /// As [`Cdr::commit_care`].
    pub async fn add_care_relationship(
        &self,
        credential: &Credential,
        committer: &Committer,
        source: Uuid,
        care: &NewCare,
    ) -> Result<(), CdrError> {
        let first = Change {
            kind: AuditChangeType::Creation,
            replaces: None,
            state: VersionLifecycleState::Complete,
            data: Some(care.of(source)),
        };
        self.commit_care(credential, committer, first).await
    }

    /// Commits `change`, one version of a care relationship, as a contribution
    /// of its own (`POST {api}demographic/contribution`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`: the `412` of a
    /// version that is no longer the latest, the `403` of a caller who may not
    /// write it and the `422` of a role or period the access policy refuses
    /// among them, and the errors of the call.
    pub async fn commit_care(
        &self,
        credential: &Credential,
        committer: &Committer,
        change: Change<PartyRelationship>,
    ) -> Result<(), CdrError> {
        let known = if committer.is_account() {
            self.known(credential).await?
        } else {
            None
        };
        let repeatable = change.replaces.is_some();
        let audit = Audit {
            committer: committer.stated(known),
            kind: change.kind,
            description: None,
        };
        let contribution = audit.contribution(vec![change])?;
        let send = async || {
            let mut request = Request::new(Method::POST, String::from("/demographic/contribution"));
            request
                .json_body(&contribution, None)
                .map_err(|source: ClientError| CdrError::Call { source })?;
            // The refusal of a period names its place only in the details.
            let request = detailed(request)?;
            self.answer(&self.api, request, credential, StatusCode::CREATED)
                .await
                .map(drop)
        };
        match send().await {
            // NOTE: RFC 9110 §9.2.2: a client may repeat a request it knows to be idempotent;
            // a version that names the one it replaces is committed once.
            Err(CdrError::Call { source }) if repeatable && source.is_retryable() => send().await,
            answer => answer,
        }
    }

    /// Reads the access policy in force (`GET {extensions}admin/access_policy`),
    /// `None` when there is none.
    async fn policy_in_force(&self, credential: &Credential) -> Result<Option<Policy>, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/access_policy"));
        match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer).map(Some),
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// How long the access policy lets access outlast a care relationship,
    /// `None` when it adds no time.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a user who may not read the policy and
    /// any other refusal, and the errors of the call.
    pub async fn care_grace(
        &self,
        credential: &Credential,
    ) -> Result<Option<jiff::Span>, CdrError> {
        // NOTE: a grace that is no duration admits nothing after the end, as the CDR reads it.
        Ok(self
            .policy_in_force(credential)
            .await?
            .and_then(|policy| policy.relationship_grace)
            .and_then(|grace| grace.value.parse().ok()))
    }

    /// The URL of the value set a care role is from: the one the access
    /// policy binds, else HL7's of [`PARTICIPATION`]. A user who may not read
    /// the policy is offered HL7's too, since the CDR checks the role against
    /// the bound one at the write.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any other refusal, and the errors of the
    /// call.
    pub async fn care_role_set(&self, credential: &Credential) -> Result<String, CdrError> {
        let policy = match self.policy_in_force(credential).await {
            Err(error) if error.refused() == Some(StatusCode::FORBIDDEN) => None,
            read => read?,
        };
        Ok(policy
            .into_iter()
            .flat_map(|policy| policy.value_sets)
            .find(|bound| bound.binding.defining_code.code_string == "care_role")
            .map_or_else(
                || PARTICIPATION_SET.to_owned(),
                |bound| bound.value_set.value,
            ))
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
    use uuid::Uuid;

    use super::{CareRole, NewCare, PARTICIPATION};
    use crate::cdr::parties::{PartyKind, id_text};

    /// An invented relationship open at its end.
    fn care() -> NewCare {
        NewCare {
            carer: Uuid::from_u128(1),
            kind: PartyKind::Group,
            role: CareRole {
                text: String::from("consultant"),
                code: String::from("CON"),
                terminology: PARTICIPATION.to_owned(),
            },
            provider: Uuid::from_u128(2),
            from: date(2026, 12, 18),
            until: None,
        }
    }

    #[test]
    fn a_relationship_names_its_subject_its_carer_and_its_period() {
        let subject = Uuid::from_u128(3);
        let body = serde_json::to_string(&care().of(subject)).expect("a body");
        assert!(body.contains(r#""_type":"PARTY_RELATIONSHIP""#), "{body}");
        let read: PartyRelationship = serde_json::from_str(&body).expect("a PARTY_RELATIONSHIP");
        assert_eq!(read.source.r#type, "PERSON");
        assert_eq!(id_text(&read.source.id), subject.to_string());
        assert_eq!(read.target.r#type, "GROUP");
        let validity = read.time_validity.expect("a period");
        assert!(validity.upper_unbounded && !validity.upper_included);
    }

    #[test]
    fn a_last_day_closes_the_period_and_belongs_to_it() {
        let ended = NewCare {
            until: Some(date(2027, 1, 31)),
            ..care()
        };
        let validity = ended.of(Uuid::nil()).time_validity.expect("a period");
        assert!(!validity.upper_unbounded && validity.upper_included);
        assert_eq!(
            validity.upper.map(|day| day.value).as_deref(),
            Some("2027-01-31")
        );
    }
}

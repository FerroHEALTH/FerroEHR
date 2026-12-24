// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Adding a care relationship to a record's subject, and the care roles one
//! may take.
//!
//! The write is the CDR's extension
//! `POST {extensions}care_relationship?subject_id=&subject_namespace=`,
//! whose body is an `under_care_of` `PARTY_RELATIONSHIP` with no `source`:
//! the CDR sets it to the `PERSON` the subject reference names (draft access
//! control package, ITS-REST Resources, Care Relationships). Its node ids are
//! those of the archetype FerroEHR ships for it.
//!
//! The care roles are the members of the value set the access policy binds
//! for `care_role`, else of HL7's own value set of `HL7_ParticipationType`
//! (the same package, Terminology, Value Sets), as the terminology server
//! expands it behind the CDR. The viewer holds no list of its own.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_base::v1_3::base_types::identification::template_id::TemplateId;
use openehr_base::v1_3::base_types::identification::terminology_id::TerminologyId;
use openehr_its::rest::client::{ClientError, Request, path_segment};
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
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::care::Subject;
use crate::cdr::parties::PartyKind;
use crate::cdr::{Cdr, CdrError, Credential, decode};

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

/// The body of the create: a `PARTY_RELATIONSHIP` with no `source`.
#[derive(Serialize)]
struct Body {
    #[serde(rename = "_type")]
    class: &'static str,
    name: DvText,
    archetype_node_id: &'static str,
    archetype_details: Archetyped,
    details: ItemStructure,
    target: PartyRef,
    time_validity: DvInterval<DvDate>,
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
    /// The relationship as the create takes it.
    fn body(&self) -> Body {
        let role = coded(&self.role.text, &self.role.code, &self.role.terminology);
        // NOTE: draft access control package, Care Relationships: a provider is named by its
        // reference, the issuer its namespace, the id its id and the type ORGANISATION.
        let provider = DvIdentifier {
            issuer: Some(DEMOGRAPHIC.to_owned()),
            assigner: None,
            id: self.provider.to_string(),
            r#type: Some(PartyKind::Organisation.class().to_owned()),
        };
        Body {
            class: "PARTY_RELATIONSHIP",
            name: coded("under_care_of", "under_care_of", ACCESS),
            archetype_node_id: ARCHETYPE,
            archetype_details: archetyped(ARCHETYPE, TEMPLATE),
            details: ItemStructure::ItemTree(Box::new(ItemTree {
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
            })),
            target: PartyRef {
                namespace: DEMOGRAPHIC.to_owned(),
                r#type: self.kind.class().to_owned(),
                id: ObjectId::HierObjectId(HierObjectId::from(self.carer)),
            },
            time_validity: DvInterval {
                lower: Some(day(self.from)),
                upper: self.until.map(day),
                lower_unbounded: false,
                upper_unbounded: self.until.is_none(),
                lower_included: true,
                upper_included: self.until.is_some(),
            },
        }
    }
}

/// The value set a coded attribute of the access policy is bound to, as
/// much of `ACCESS_POLICY` as the viewer reads here.
#[derive(Deserialize)]
struct Policy {
    #[serde(default)]
    value_sets: Vec<Bound>,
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

/// The extract of a value set: its members by code.
#[derive(Deserialize)]
struct Extract {
    terms: Option<BTreeMap<String, Term>>,
}

/// One member of a value set.
#[derive(Deserialize)]
struct Term {
    code: String,
    text: Option<String>,
    code_system: Option<String>,
    #[serde(default)]
    attributes: BTreeMap<String, String>,
}

impl Extract {
    /// The members a user can select as care roles, by their text: FHIR R4
    /// `ValueSet.expansion.contains.abstract` keeps the others for navigation.
    fn roles(self) -> Vec<CareRole> {
        let mut roles: Vec<CareRole> = self
            .terms
            .unwrap_or_default()
            .into_values()
            .filter(|term| {
                term.attributes
                    .get("abstract")
                    .is_none_or(|is| is != "true")
            })
            .map(|term| CareRole {
                text: term.text.unwrap_or_else(|| term.code.clone()),
                code: term.code,
                terminology: term.code_system.unwrap_or_else(|| PARTICIPATION.to_owned()),
            })
            .collect();
        roles.sort_by_cached_key(|role| (role.text.to_lowercase(), role.code.clone()));
        roles
    }
}

impl Cdr {
    /// Adds `care` to `subject`
    /// (`POST {extensions}care_relationship?subject_id=&subject_namespace=`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, and the errors
    /// of the call.
    pub async fn add_care_relationship(
        &self,
        credential: &Credential,
        subject: &Subject,
        care: &NewCare,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, String::from("/care_relationship"));
        request.query("subject_id", &subject.id);
        request.query("subject_namespace", &subject.namespace);
        request
            .header("Prefer", "return=minimal")
            .and_then(|()| request.json_body(&care.body(), None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.extensions, request, credential, StatusCode::CREATED)
            .await
            .map(drop)
    }

    /// The URL of the value set a care role is from: the one the access
    /// policy binds (`GET {extensions}admin/access_policy`), else HL7's of
    /// [`PARTICIPATION`]. A user who may not read the policy is offered HL7's
    /// too, since the CDR checks the role against the bound one at the write.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any other refusal, and the errors of the
    /// call.
    pub async fn care_role_set(&self, credential: &Credential) -> Result<String, CdrError> {
        let request = Request::new(Method::GET, String::from("/admin/access_policy"));
        let policy: Policy = match self
            .answer(&self.extensions, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => decode(&answer)?,
            Err(error)
                if matches!(
                    error.refused(),
                    Some(StatusCode::NOT_FOUND | StatusCode::FORBIDDEN)
                ) =>
            {
                return Ok(PARTICIPATION_SET.to_owned());
            }
            Err(error) => return Err(error),
        };
        Ok(policy
            .value_sets
            .into_iter()
            .find(|bound| bound.binding.defining_code.code_string == "care_role")
            .map_or_else(
                || PARTICIPATION_SET.to_owned(),
                |bound| bound.value_set.value,
            ))
    }

    /// Reads the care roles of the value set at `set`, those a relationship may
    /// take
    /// (`GET {extensions}terminology/{terminology_id}/value_set/{value_set_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `404` of a
    /// CDR with no terminology extension among them, and the errors of the
    /// calls.
    pub async fn care_roles(
        &self,
        credential: &Credential,
        set: &str,
    ) -> Result<Vec<CareRole>, CdrError> {
        let request = Request::new(
            Method::GET,
            format!(
                "/terminology/{PARTICIPATION}/value_set/{}",
                path_segment(&set)
            ),
        );
        let extract: Extract = decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(extract.roles())
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
    use uuid::Uuid;

    use super::{CareRole, Extract, NewCare, PARTICIPATION};
    use crate::cdr::parties::PartyKind;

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
    fn a_body_names_no_source_and_reads_as_a_relationship_once_it_has_one() {
        let body = serde_json::to_string(&care().body()).expect("a body");
        assert!(!body.contains(r#""source""#), "the CDR sets the source");
        let sourced = body.replacen(
            '{',
            r#"{"source":{"_type":"PARTY_REF","namespace":"demographic","type":"PERSON","id":{"_type":"HIER_OBJECT_ID","value":"4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01"}},"#,
            1,
        );
        let read: PartyRelationship = serde_json::from_str(&sourced).expect("a PARTY_RELATIONSHIP");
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
        let validity = ended.body().time_validity;
        assert!(!validity.upper_unbounded && validity.upper_included);
        assert_eq!(
            validity.upper.map(|day| day.value).as_deref(),
            Some("2027-01-31")
        );
    }

    #[test]
    fn a_value_sets_members_are_roles_by_text_each_in_its_own_code_system() {
        let extract: Extract = serde_json::from_str(
            r#"{"terms": {
                "RESP": {"code": "RESP", "text": "responsible party", "code_system": "HL7_ParticipationType"},
                "A1": {"code": "A1", "text": "Attending", "code_system": "http://example.org/cs"},
                "Z": {"code": "Z"},
                "_G": {"code": "_G", "text": "A group", "attributes": {"abstract": "true"}}
            }}"#,
        )
        .expect("an extract");
        let roles = extract.roles();
        let listed: Vec<_> = roles
            .iter()
            .map(|role| (role.text.as_str(), role.terminology.as_str()))
            .collect();
        assert_eq!(
            listed,
            [
                ("Attending", "http://example.org/cs"),
                ("responsible party", PARTICIPATION),
                ("Z", PARTICIPATION)
            ]
        );
    }
}

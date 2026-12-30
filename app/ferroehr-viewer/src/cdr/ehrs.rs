// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The write that makes a new EHR: the ITS-REST 1.1.0 EHR API's `POST /ehr` or
//! `PUT /ehr/{ehr_id}`.
//!
//! No subject id reaches a request line: the subject travels in the
//! `EHR_STATUS` body.

use std::fmt;

use http::{Method, StatusCode};
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::common::archetyped::archetyped::Archetyped;
use openehr_rm::v1_2::common::generic::party_self::PartySelf;
use openehr_rm::v1_2::data_types::text::dv_text::{DvText, DvTextData};
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use serde::Deserialize;
use uuid::Uuid;

use crate::cdr::{Cdr, CdrError, Credential};

/// The archetype of the `EHR_STATUS` a new EHR is created with.
const EHR_STATUS_ARCHETYPE: &str = "openEHR-EHR-EHR_STATUS.generic.v1";

/// The subject a new EHR is for: the issuer of its id and the id.
#[derive(Clone, PartialEq, Eq)]
pub struct Subject {
    /// The issuer of the id, such as a hospital's patient number.
    pub namespace: String,
    /// The id the issuer gave the subject.
    pub id: String,
}

impl fmt::Debug for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subject").finish_non_exhaustive()
    }
}

/// What a new EHR is made with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEhr {
    /// The EHR id, or `None` for the CDR to choose one.
    pub ehr_id: Option<Uuid>,
    /// The subject, or `None` for an EHR with no subject.
    pub subject: Option<Subject>,
    /// `EHR_STATUS.is_queryable`.
    pub queryable: bool,
    /// `EHR_STATUS.is_modifiable`.
    pub modifiable: bool,
}

impl NewEhr {
    /// The `EHR_STATUS` the EHR is created with (RM 1.2.0 `EHR_STATUS`).
    ///
    /// `EHR_STATUS` is an archetype root, so it carries its
    /// `archetype_details`; a subject is a `PARTY_SELF` whose `PARTY_REF` to
    /// a `PERSON` holds the id as a `GENERIC_ID` of the issuer's scheme.
    #[must_use]
    pub fn ehr_status(&self) -> EhrStatus {
        EhrStatus {
            name: DvText::DvText(DvTextData {
                value: String::from("EHR Status"),
                hyperlink: None,
                formatting: None,
                mappings: None,
                language: None,
                encoding: None,
            }),
            archetype_node_id: EHR_STATUS_ARCHETYPE.to_owned(),
            uid: None,
            links: None,
            archetype_details: Some(Box::new(Archetyped {
                archetype_id: ArchetypeId {
                    value: EHR_STATUS_ARCHETYPE.to_owned(),
                },
                template_id: None,
                rm_version: String::from("1.2.0"),
            })),
            feeder_audit: None,
            subject: PartySelf {
                external_ref: self.subject.as_ref().map(|subject| {
                    Box::new(PartyRef {
                        namespace: subject.namespace.clone(),
                        r#type: String::from("PERSON"),
                        id: ObjectId::GenericId(GenericId {
                            value: subject.id.clone(),
                            scheme: subject.namespace.clone(),
                        }),
                    })
                }),
            },
            is_queryable: self.queryable,
            is_modifiable: self.modifiable,
            other_details: None,
        }
    }
}

/// The representation of a created EHR, its id alone.
#[derive(Deserialize)]
struct Created {
    ehr_id: Value,
}

/// An `ehr_id` as the EHR resource carries it.
#[derive(Deserialize)]
struct Value {
    value: Uuid,
}

impl Cdr {
    /// Creates the EHR `new` describes and answers its id: `POST /ehr`, or
    /// `PUT /ehr/{ehr_id}` for a given id, each with the `EHR_STATUS` and
    /// `Prefer: return=representation` (ITS-REST 1.1.0 EHR API,
    /// `ehr_create` and `ehr_create_with_id`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `201`, among them the
    /// `409` of a subject or an id the CDR already holds, and the errors of
    /// the call.
    pub async fn create_ehr(
        &self,
        credential: &Credential,
        new: &NewEhr,
    ) -> Result<Uuid, CdrError> {
        let mut request = match new.ehr_id {
            Some(ehr_id) => Request::new(Method::PUT, format!("/ehr/{ehr_id}")),
            None => Request::new(Method::POST, String::from("/ehr")),
        };
        request
            .header("Prefer", "return=representation")
            .and_then(|()| request.json_body(&new.ehr_status(), None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        let answer = self
            .answer(&self.api, request, credential, StatusCode::CREATED)
            .await?;
        let created: Created = super::decode(&answer)?;
        Ok(created.ehr_id.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_of_a_new_ehr_is_an_ehr_status_of_the_rm() {
        let new = NewEhr {
            ehr_id: None,
            subject: Some(Subject {
                namespace: "example.mrn".to_owned(),
                id: "SYN-000-4821".to_owned(),
            }),
            queryable: true,
            modifiable: false,
        };
        let text = openehr_its::json::to_canonical_json(&new.ehr_status());
        assert!(
            text.starts_with(r#"{"_type":"EHR_STATUS""#),
            "the body names its type"
        );
        let status: EhrStatus = openehr_its::json::from_canonical_json(&text)
            .expect("the body is a canonical EHR_STATUS");
        assert_eq!(
            status,
            new.ehr_status(),
            "the body reads back as it was written"
        );
        assert!(status.is_queryable && !status.is_modifiable);
        assert!(status.subject.external_ref.is_some());
    }

    #[test]
    fn a_new_ehr_with_no_subject_has_a_bare_party_self() {
        let new = NewEhr {
            ehr_id: None,
            subject: None,
            queryable: true,
            modifiable: true,
        };
        let text = openehr_its::json::to_canonical_json(&new.ehr_status());
        assert!(
            text.starts_with(r#"{"_type":"EHR_STATUS""#),
            "the body names its type"
        );
        let status: EhrStatus = openehr_its::json::from_canonical_json(&text)
            .expect("the body is a canonical EHR_STATUS");
        assert_eq!(
            status,
            new.ehr_status(),
            "the body reads back as it was written"
        );
        assert!(status.subject.external_ref.is_none());
    }
}

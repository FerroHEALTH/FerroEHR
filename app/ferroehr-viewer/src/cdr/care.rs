// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships: the subject's `under_care_of`
//! `PARTY_RELATIONSHIP`s and the party each one names as its carer.
//!
//! The list is the CDR's AQL (`POST {api}query/aql` rooted at
//! `PARTY_RELATIONSHIP`, FerroEHR's extension of QUERY 1.1). The CDR leaves out
//! one the user may not read and logs the patient of each one it answers. A
//! carer is read from the Demographic API,
//! `GET {api}demographic/{kind}/{uid_based_id}`.

use std::collections::BTreeMap;

use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::VersionLifecycleState;
use serde::Deserialize as _;
use uuid::Uuid;

use crate::cdr::parties::{Listed, PartyKind, id_text, object_id};
use crate::cdr::patients::Subject;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The care relationships whose source is the `PERSON` `$person`, the current
/// version of each with its lifecycle state.
const OF_PERSON: &str = "SELECT r, v/lifecycle_state/defining_code/code_string \
     FROM VERSION v CONTAINS PARTY_RELATIONSHIP r \
     WHERE r/source/id/value = $person \
     AND r/name/defining_code/code_string = 'under_care_of' \
     ORDER BY r/uid/value";

/// A care relationship as its current version holds it.
#[derive(Clone)]
pub struct Care {
    /// The relationship.
    pub relationship: PartyRelationship,
    /// Whether the access policy counts it: a complete or an incomplete one
    /// (draft access control package, Care Relationships).
    pub counts: bool,
}

impl std::fmt::Debug for Care {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Care")
            .field("counts", &self.counts)
            .finish_non_exhaustive()
    }
}

impl Subject {
    /// Whether `party` is this subject: its reference names the party by its
    /// own id or by the identifier the party carries.
    #[must_use]
    pub fn names(&self, party: &Listed) -> bool {
        self.id == party.uid
            || party
                .identifier
                .as_ref()
                .is_some_and(|identifier| identifier.id == self.id)
    }
}

/// The subject the record's status refers to, `None` for a record with no
/// subject reference.
#[must_use]
pub fn subject_of(status: &EhrStatus) -> Option<Subject> {
    let reference = status.subject.external_ref.as_deref()?;
    let id = match &reference.id {
        ObjectId::GenericId(id) => id.value.clone(),
        ObjectId::HierObjectId(id) => id.value().to_owned(),
        _ => return None,
    };
    Some(Subject {
        namespace: reference.namespace.clone(),
        id,
    })
}

impl Cdr {
    /// Reads the care relationships of `subject` the user may read, ended ones
    /// too; none for a subject no `PERSON` of the CDR is.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row is not one relationship, and the
    /// errors of the calls.
    pub async fn care_relationships(
        &self,
        credential: &Credential,
        subject: &Subject,
    ) -> Result<Vec<Care>, CdrError> {
        let Some(person) = self.person_of(credential, subject).await? else {
            return Ok(Vec::new());
        };
        let parameters = BTreeMap::from([("person", person.to_string())]);
        self.query(credential, Scope::Population, OF_PERSON, &parameters)
            .await?
            .rows
            .iter()
            .map(|row| match row.as_slice() {
                [relationship, state] => Ok(Care {
                    relationship: PartyRelationship::deserialize(relationship)
                        .map_err(|_unread| CdrError::Shape)?,
                    counts: [
                        VersionLifecycleState::Complete,
                        VersionLifecycleState::Incomplete,
                    ]
                    .iter()
                    .any(|counted| state.as_str() == Some(counted.code())),
                }),
                _ => Err(CdrError::Shape),
            })
            .collect()
    }

    /// Reads the party `target` names
    /// (`GET {api}demographic/{kind}/{uid_based_id}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a reference to no party class or with
    /// no id the Demographic API addresses, [`CdrError::Status`] for any
    /// answer but `200`, and the errors of the call.
    pub async fn carer(
        &self,
        credential: &Credential,
        target: &PartyRef,
    ) -> Result<Party, CdrError> {
        let kind = PartyKind::of_class(&target.r#type).ok_or(CdrError::Shape)?;
        let uid: Uuid = object_id(id_text(&target.id))
            .parse()
            .map_err(|_unparsed| CdrError::Shape)?;
        self.party(credential, kind, uid).await
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::OF_PERSON;
    use crate::cdr::parties::{Identifier, Listed, PartyKind};
    use crate::cdr::patients::Subject;

    #[test]
    fn the_query_parses() {
        assert!(parse_str(OF_PERSON).is_ok());
    }

    #[test]
    fn a_subject_names_the_party_of_its_id_or_its_identifier_and_no_other() {
        let party = Listed {
            uid: String::from("4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01"),
            kind: Some(PartyKind::Person),
            name: None,
            identifier: Some(Identifier {
                issuer: None,
                id: String::from("SYN-1"),
            }),
            roles: Vec::new(),
            relationships: 0,
        };
        let subject = |id: &str| Subject {
            namespace: String::from("example.mrn"),
            id: id.to_owned(),
        };
        assert!(subject("SYN-1").names(&party));
        assert!(subject("4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e01").names(&party));
        assert!(!subject("SYN-2").names(&party));
    }
}

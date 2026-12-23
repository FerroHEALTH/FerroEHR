// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships: the subject's `under_care_of`
//! `PARTY_RELATIONSHIP`s and the party each one names as its carer.
//!
//! The list is the CDR's extension
//! `GET {extensions}care_relationship?subject_id=&subject_namespace=`, which
//! answers the relationships live on `at` (today when absent), and the ended
//! ones too with `all=true` (draft access control package, ITS-REST
//! Resources, Care Relationships). `?carer=` lists the reverse, a page of the
//! relationships that reach a party. A carer is read from the Demographic API,
//! `GET {api}demographic/{kind}/{uid_based_id}`. The subject id travels in
//! the query string of the call to the CDR and nowhere else.

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::Request;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use uuid::Uuid;

use crate::cdr::parties::{Listed, PartyKind, id_text, object_id};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The subject of a record, as its `EHR_STATUS` refers to it.
#[derive(Clone, PartialEq, Eq)]
pub struct Subject {
    /// `PARTY_REF.namespace`.
    pub namespace: String,
    /// The id the namespace gives the subject.
    pub id: String,
}

impl std::fmt::Debug for Subject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Subject")
            .field("namespace", &self.namespace)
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

/// Which relationships a list holds: those live on a day, or every one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    /// The day the relationships are live on, today when `None`.
    pub at: Option<Date>,
    /// The ended relationships too.
    pub all: bool,
}

impl Cdr {
    /// Reads the care relationships of `subject` in `span`
    /// (`GET {extensions}care_relationship?subject_id=&subject_namespace=`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn care_relationships(
        &self,
        credential: &Credential,
        subject: &Subject,
        span: Span,
    ) -> Result<Vec<PartyRelationship>, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/care_relationship"));
        request.query("subject_id", &subject.id);
        request.query("subject_namespace", &subject.namespace);
        if let Some(at) = span.at {
            request.query("at", at.to_string());
        }
        if span.all {
            request.query("all", "true");
        }
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Reads the care relationships that reach the party `carer` today, at
    /// most `fetch` of them from `offset`
    /// (`GET {extensions}care_relationship?carer=&offset=&fetch=`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn care_reaching(
        &self,
        credential: &Credential,
        carer: Uuid,
        offset: u32,
        fetch: u16,
    ) -> Result<Vec<PartyRelationship>, CdrError> {
        let mut request = Request::new(Method::GET, String::from("/care_relationship"));
        request.query("carer", carer.to_string());
        request.query("offset", offset.to_string());
        request.query("fetch", fetch.to_string());
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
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
    use super::Subject;
    use crate::cdr::parties::{Identifier, Listed, PartyKind};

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

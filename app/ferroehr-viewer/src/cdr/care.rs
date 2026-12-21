// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's care relationships: the subject's `under_care_of`
//! `PARTY_RELATIONSHIP`s and the party each one names as its carer.
//!
//! The list is the CDR's extension
//! `GET {extensions}care_relationship?subject_id=&subject_namespace=`, which
//! answers the relationships live on `at` (today when absent), and the ended
//! ones too with `all=true` (draft access control package, ITS-REST
//! Resources, Care Relationships). A carer is read from the Demographic API,
//! `GET {api}demographic/{kind}/{uid_based_id}`. The subject id travels in
//! the query string of the call to the CDR and nowhere else.

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{Request, path_segment};
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::demographic::party_relationship::PartyRelationship;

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

/// Which relationships a list holds: those live on a day, or every one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span {
    /// The day the relationships are live on, today when `None`.
    pub at: Option<Date>,
    /// The ended relationships too.
    pub all: bool,
}

/// The Demographic API's path segment of a party class a `PARTY_REF.type`
/// names, `None` for a class outside the five.
#[must_use]
pub fn segment(class: &str) -> Option<&'static str> {
    match class {
        "PERSON" => Some("person"),
        "ORGANISATION" => Some("organisation"),
        "GROUP" => Some("group"),
        "AGENT" => Some("agent"),
        "ROLE" => Some("role"),
        _ => None,
    }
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
        let kind = segment(&target.r#type).ok_or(CdrError::Shape)?;
        let id = crate::views::care::object_of(target).ok_or(CdrError::Shape)?;
        self.send(
            Request::new(
                Method::GET,
                format!("/demographic/{kind}/{}", path_segment(&id)),
            ),
            credential,
        )
        .await
    }
}

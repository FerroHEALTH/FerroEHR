// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom a record is about: the head every page of a record shows.
//!
//! The `EHR_STATUS` of the record names the subject and says whether the record is
//! queryable and modifiable (ITS-REST 1.1.0, `GET {api}ehr/{ehr_id}/ehr_status`),
//! and the `PERSON` the subject is holds the name, the date of birth and the sex,
//! read with AQL as the patient list reads them. A header of the status says what
//! holds of the whole record: since when it is archived, and since when a merge of
//! its patient is undone while nobody has decided whose its documents are. A person
//! can have another record, as after a merge, which a third read finds.
//! The CDR writes each read to its access log.
//!
//! An administrator also opens pages of a record they
//! may not read, its legal marks and its access log among them. Of such a
//! record the CDR says that it is there where it answers its restriction
//! register (`GET {extensions}admin/restriction`, its own extension), which it
//! answers of a record under a restriction of processing too, and the page
//! names nobody.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::{Answer, Request};
use openehr_rm::v1_2::demographic::party::Party;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::marks::{Register, Restrictions};
use crate::cdr::patients::{NameUnknown, PartySelf, Subject};
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The header in which the CDR says what holds of the whole record, its own
/// extension.
pub(super) const NOTICES: &str = "ferroehr-notices";

/// As much of an `EHR_STATUS` as the head of a record shows.
#[derive(Deserialize)]
struct Status {
    subject: Option<PartySelf>,
    // NOTE: RM ehr_status.adoc: both flags are 1..1, but a draft status can be stored without
    // one, which then says nothing against the record.
    is_queryable: Option<bool>,
    is_modifiable: Option<bool>,
}

/// Since when the fact `kind` holds of the whole record `answer` opens.
fn since(answer: &Answer, kind: &str) -> Option<String> {
    answer.header(NOTICES)?.split(", ").find_map(|notice| {
        let (told, since) = notice.split_once('=')?;
        (told == kind).then(|| since.to_owned())
    })
}

/// The subject of one record.
#[derive(Clone, PartialEq, Eq)]
pub struct RecordSubject {
    /// The EHR id.
    pub ehr_id: Uuid,
    /// The current `EHR_STATUS.is_queryable`.
    pub is_queryable: bool,
    /// The current `EHR_STATUS.is_modifiable`.
    pub is_modifiable: bool,
    /// The subject id, masked to its last characters.
    pub subject_id: Option<String>,
    /// The subject's namespace.
    pub subject_namespace: Option<String>,
    /// The subject's name.
    pub name: Option<String>,
    /// Why nobody is named, when the `PERSON` holds a name.
    pub name_unknown: Option<NameUnknown>,
    /// The subject's date of birth, `YYYY-MM-DD`.
    pub birth_date: Option<String>,
    /// The subject's sex.
    pub sex: Option<String>,
    /// Since when the EHR is archived, whole or in part, when it is.
    pub archived_at: Option<String>,
    /// Since when a merge of the subject with another patient is undone while
    /// nobody has decided whose the documents written meanwhile are.
    pub undone_merge_since: Option<String>,
    /// The day since when nobody knows whether another record is the subject's too.
    pub in_doubt_since: Option<String>,
    /// The other records of the same person the user may read, newest first.
    pub others: Vec<OtherRecord>,
    /// Whether another record of the person that is archived or not queryable
    /// is left out of `others` without a word of the CDR.
    pub others_untold: bool,
}

/// Another record of the person a record is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherRecord {
    /// The EHR id.
    pub ehr_id: Uuid,
    /// When the EHR was created.
    pub created: String,
}

impl fmt::Debug for RecordSubject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecordSubject")
            .field("ehr_id", &self.ehr_id)
            .field("card", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

/// What a page an administrator opens on a record says of whom it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Apart {
    /// The user may read whom the record is about.
    Known(Box<RecordSubject>),
    /// The CDR holds the record and does not tell the user whom it is about.
    Unnamed,
    /// The CDR holds no such record for the user.
    Absent,
}

impl Cdr {
    /// Reads whom the EHR `ehr_id` is about, `None` when the CDR holds no such
    /// EHR for the user.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` and `404`, and
    /// the errors of the call.
    pub async fn record(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<RecordSubject>, CdrError> {
        let Some((about, person)) = self.whom(credential, ehr_id).await? else {
            return Ok(None);
        };
        let (others, others_untold) = match &person {
            Some((person, subject)) => self.others_of(credential, ehr_id, person, subject).await?,
            None => (Vec::new(), false),
        };
        Ok(Some(RecordSubject {
            others,
            others_untold,
            ..about
        }))
    }

    /// Reads whom the EHR `ehr_id` is about and nothing of their other records,
    /// with the `PERSON` that says so and the subject that names it, `None` as
    /// [`Cdr::record`].
    ///
    /// # Errors
    /// As [`Cdr::record`].
    pub(in crate::cdr) async fn whom(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<(RecordSubject, Option<(Party, Subject)>)>, CdrError> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_status"));
        let answer = match self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => answer,
            Err(error) if error.refused() == Some(StatusCode::NOT_FOUND) => return Ok(None),
            Err(error) => return Err(error),
        };
        let status: Status = decode(&answer)?;
        let subject = status.subject.and_then(PartySelf::subject);
        let flags = (
            status.is_queryable.unwrap_or(true),
            status.is_modifiable.unwrap_or(true),
        );
        let (about, person) = self.named(credential, ehr_id, flags, subject).await?;
        let about = RecordSubject {
            archived_at: since(&answer, "archived"),
            undone_merge_since: since(&answer, "undone-merge"),
            in_doubt_since: since(&answer, "record-in-doubt"),
            ..about
        };
        Ok(Some((about, person)))
    }

    /// Reads whom the EHR `ehr_id` is about for a page an administrator opens
    /// on a record they may not read.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::record`], its `403` among them for a user
    /// the record's restriction register is refused to.
    pub async fn record_apart(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Apart, CdrError> {
        let forbidden = |error: &CdrError| error.refused() == Some(StatusCode::FORBIDDEN);
        let refused = match self.record(credential, ehr_id).await {
            Ok(Some(about)) => return Ok(Apart::Known(Box::new(about))),
            Ok(None) => None,
            Err(error) if forbidden(&error) => Some(error),
            Err(error) => return Err(error),
        };
        match self
            .legal_register::<Restrictions>(credential, Register::Restriction, ehr_id)
            .await
        {
            Ok(_) => Ok(Apart::Unnamed),
            Err(error) if forbidden(&error) || error.refused() == Some(StatusCode::NOT_FOUND) => {
                refused.map_or(Ok(Apart::Absent), Err)
            }
            Err(error) => Err(error),
        }
    }
}

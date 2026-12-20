// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads and the delete of one record.
//!
//! Its header is its row of the CDR's patient list, the summary's lists are
//! read by AQL over the archetypes they name, and the delete removes the
//! whole EHR (ITS-REST 1.1.0 Admin API, `DELETE /admin/ehr/{ehr_id}`).
//!
//! Each AQL text is a constant here and the EHR id is its one parameter, so
//! the CDR writes every read to its access log against that EHR.

use std::collections::BTreeMap;
use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::Request;
use openehr_its::rest::generated::query::ResultSet;
use uuid::Uuid;

use crate::cdr::patients::{Patient, PatientQuery};
use crate::cdr::{Cdr, CdrError, Credential};

/// The record's latest compositions, newest first.
pub const RECENT: &str = "SELECT c/uid/value, c/name/value, c/composer/name, \
     c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 4";

/// The record's problems and diagnoses, newest first.
///
/// Each comes with its code, onset, severity and date of resolution and the
/// composer who recorded it
/// (`openEHR-EHR-EVALUATION.problem_diagnosis.v1`: `at0002`, `at0077`,
/// `at0005` and `at0030`).
pub const PROBLEMS: &str = "SELECT c/uid/value, \
     p/data[at0001]/items[at0002]/value/value, \
     p/data[at0001]/items[at0002]/value/defining_code/terminology_id/value, \
     p/data[at0001]/items[at0002]/value/defining_code/code_string, \
     p/data[at0001]/items[at0077]/value/value, \
     p/data[at0001]/items[at0005]/value/value, \
     c/composer/name, \
     p/data[at0001]/items[at0030]/value/value \
     FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS EVALUATION p[openEHR-EHR-EVALUATION.problem_diagnosis.v1] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 200";

/// The record's medication orders, newest first.
///
/// Each comes with its directions, route, start and stop and the composer
/// who ordered it (`openEHR-EHR-INSTRUCTION.medication_order.v3`: `at0070`, `at0009`,
/// `at0091`, and `at0012` and `at0013` of the order details `at0113`).
pub const MEDICATION: &str = "SELECT c/uid/value, \
     i/activities[at0001]/description[at0002]/items[at0070]/value/value, \
     i/activities[at0001]/description[at0002]/items[at0009]/value/value, \
     i/activities[at0001]/description[at0002]/items[at0091]/value/value, \
     i/activities[at0001]/description[at0002]/items[at0113]/items[at0012]/value/value, \
     i/activities[at0001]/description[at0002]/items[at0113]/items[at0013]/value/value, \
     c/composer/name \
     FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS INSTRUCTION i[openEHR-EHR-INSTRUCTION.medication_order.v3] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 200";

/// The record's allergies and intolerances with the manifestation of a
/// reaction (`openEHR-EHR-EVALUATION.adverse_reaction_risk.v1`, `at0002` and
/// `at0011`).
pub const ALLERGIES: &str = "SELECT c/uid/value, \
     a/data[at0001]/items[at0002]/value/value, \
     a/data[at0001]/items[at0009]/items[at0011]/value/value \
     FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS EVALUATION a[openEHR-EHR-EVALUATION.adverse_reaction_risk.v1] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 5";

/// One row of a summary's list: the composition that holds it and its text
/// cells in the order the query selects them.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    /// The composition's version id.
    pub composition: Option<String>,
    /// The text of each further cell, `None` where it is empty or no text.
    pub cells: Vec<Option<String>>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("cells", &self.cells.len())
            .finish_non_exhaustive()
    }
}

impl Entry {
    /// The entries of `set`, one per row.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row has no cell.
    pub fn of(set: ResultSet) -> Result<Vec<Self>, CdrError> {
        set.rows
            .into_iter()
            .map(|row| {
                let mut cells = row.into_iter().map(|cell| {
                    // NOTE: no specification governs this: our own design; a cell that holds no
                    // text (an absent node is `null`) is drawn empty, never as its JSON.
                    cell.as_str()
                        .map(str::to_owned)
                        .filter(|text| !text.is_empty())
                });
                let composition = cells.next().ok_or(CdrError::Shape)?;
                Ok(Self {
                    composition,
                    cells: cells.collect(),
                })
            })
            .collect()
    }
}

impl Cdr {
    /// Reads the patient-list row of the EHR `ehr_id`, or `None` when the
    /// CDR holds no such EHR.
    ///
    /// # Errors
    /// Returns the errors of [`Cdr::patients`].
    pub async fn record(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<Patient>, CdrError> {
        let query = PatientQuery {
            ehr_id: Some(ehr_id),
            limit: 1,
            ..PatientQuery::default()
        };
        let list = self.patients(credential, &query).await?;
        Ok(list.patients.into_iter().next())
    }

    /// Runs the record query `aql` over the EHR `ehr_id` and reads its rows.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row has no cell, and the errors of
    /// [`Cdr::query`].
    pub async fn entries(
        &self,
        credential: &Credential,
        aql: &str,
        ehr_id: Uuid,
    ) -> Result<Vec<Entry>, CdrError> {
        let parameters = BTreeMap::from([("ehr_id", ehr_id.to_string())]);
        Entry::of(self.query(credential, aql, &parameters).await?)
    }

    /// Deletes the EHR `ehr_id` and everything it holds, for good
    /// (`DELETE {api}admin/ehr/{ehr_id}`, ITS-REST 1.1.0 Admin API).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `405` of a CDR whose admin API is off, and the errors of the call.
    pub async fn delete_ehr(&self, credential: &Credential, ehr_id: Uuid) -> Result<(), CdrError> {
        let request = Request::new(Method::DELETE, format!("/admin/ehr/{ehr_id}"));
        self.answer(&self.api, request, credential, StatusCode::NO_CONTENT)
            .await
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use openehr_query::parser::parse_str;

    use super::{ALLERGIES, MEDICATION, PROBLEMS, RECENT};

    #[test]
    fn every_record_query_parses() {
        for aql in [RECENT, PROBLEMS, MEDICATION, ALLERGIES] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }
}

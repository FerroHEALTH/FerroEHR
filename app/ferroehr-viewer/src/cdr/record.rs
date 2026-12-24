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
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::query::ResultSet;
use uuid::Uuid;

use crate::cdr::patients::{Patient, PatientQuery};
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential};

/// The response header of `GET /ehr/{ehr_id}` that says since when the EHR is
/// archived, FerroEHR's own.
const ARCHIVED_SINCE: &str = "ferroehr-archived-since";

/// What every page of a record leads with.
#[derive(Debug)]
pub struct Head {
    /// The record's patient-list row, `None` when the list leaves it out.
    pub row: Result<Option<Patient>, CdrError>,
    /// Since when the record is archived, whole or in part, when it is known
    /// to be.
    pub archived_at: Option<String>,
}

/// The most rows of one list of a record the viewer shows.
///
/// The query asks for one more, so a list the limit cuts off is known as
/// such and never drawn as the whole of what the record holds.
pub const MOST: usize = 200;

/// The most laboratory results the viewer shows, one more of which
/// [`RESULTS`] asks for.
pub const MOST_RESULTS: usize = 500;

/// The most compositions of the summary, of which it says "recent".
pub const MOST_RECENT: usize = 4;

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
     ORDER BY c/context/start_time/value DESC LIMIT 201";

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
     ORDER BY c/context/start_time/value DESC LIMIT 201";

/// The record's allergies and intolerances with the manifestation of a
/// reaction (`openEHR-EHR-EVALUATION.adverse_reaction_risk.v1`, `at0002` and
/// `at0011`).
pub const ALLERGIES: &str = "SELECT c/uid/value, \
     a/data[at0001]/items[at0002]/value/value, \
     a/data[at0001]/items[at0009]/items[at0011]/value/value \
     FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS EVALUATION a[openEHR-EHR-EVALUATION.adverse_reaction_risk.v1] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 201";

/// The record's laboratory results, one row per analyte, newest first.
///
/// Each comes with its test, the analyte's name, its value with its units,
/// the normal status and normal range the value carries (RM 1.2.0
/// `DV_ORDERED`), the laboratory's reference range text, the time of the
/// result's event and the receiving laboratory
/// (`openEHR-EHR-OBSERVATION.laboratory_test_result.v1`: `at0005`, the
/// protocol's `openEHR-EHR-CLUSTER.organisation.v1`;
/// `openEHR-EHR-CLUSTER.laboratory_test_analyte.v1`: `at0024`, `at0001`,
/// `at0004`). A result that is no quantity comes as its text, its ordinal's
/// symbol, its proportion or the null flavour of its absence, and a
/// magnitude with its `DV_QUANTIFIED.magnitude_status` and its precision.
pub const RESULTS: &str = "SELECT c/uid/value, \
     o/data[at0001]/events[at0002]/data[at0003]/items[at0005]/value/value, \
     a/items[at0024]/value/value, \
     a/items[at0001]/value/magnitude, \
     a/items[at0001]/value/units, \
     a/items[at0001]/value/normal_status/code_string, \
     a/items[at0001]/value/normal_range/lower/magnitude, \
     a/items[at0001]/value/normal_range/upper/magnitude, \
     a/items[at0004]/value/value, \
     o/data[at0001]/events[at0002]/time/value, \
     o/protocol[at0004]/items[openEHR-EHR-CLUSTER.organisation.v1]/items[at0001]/value/value, \
     a/items[at0001]/value/magnitude_status, \
     a/items[at0001]/value/value, \
     a/items[at0001]/value/symbol/value, \
     a/items[at0001]/value/numerator, \
     a/items[at0001]/value/denominator, \
     a/items[at0001]/value/type, \
     a/items[at0001]/null_flavour/value, \
     a/items[at0001]/value/precision, \
     a/items[at0001]/value/normal_range/lower/precision, \
     a/items[at0001]/value/normal_range/upper/precision \
     FROM EHR e CONTAINS COMPOSITION c \
     CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1] \
     CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 501";

/// A vital sign the summary's strip shows, each read as its latest reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Vital {
    /// Systolic over diastolic (`openEHR-EHR-OBSERVATION.blood_pressure.v2`).
    BloodPressure,
    /// The pulse rate (`openEHR-EHR-OBSERVATION.pulse.v2`).
    Pulse,
    /// The body temperature (`openEHR-EHR-OBSERVATION.body_temperature.v2`).
    Temperature,
    /// The respiration rate (`openEHR-EHR-OBSERVATION.respiration.v2`).
    Respiration,
    /// The oxygen saturation (`openEHR-EHR-OBSERVATION.pulse_oximetry.v1`).
    Spo2,
    /// The level of consciousness (`openEHR-EHR-OBSERVATION.acvpu.v1`).
    Consciousness,
    /// The NEWS2 total score (`openEHR-EHR-OBSERVATION.news2.v1`).
    News2,
}

/// The query of each vital sign, for its latest reading.
///
/// Each selects the event's time, the value, the normal status it carries
/// (RM 1.2.0 `DV_ORDERED`), its units, for a blood pressure the diastolic
/// value, and the `DV_QUANTIFIED.magnitude_status` and precision of
/// each magnitude.
pub const VITALS: [(Vital, &str); 7] = [
    (
        Vital::BloodPressure,
        "SELECT c/uid/value, o/data[at0001]/events[at0006]/time/value, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/normal_status/code_string, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/units, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude_status, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude_status, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/precision, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/precision \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0001]/events[at0006]/time/value DESC LIMIT 1",
    ),
    (
        Vital::Pulse,
        "SELECT c/uid/value, o/data[at0002]/events[at0003]/time/value, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/normal_status/code_string, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude_status, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/precision \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0002]/events[at0003]/time/value DESC LIMIT 1",
    ),
    (
        Vital::Temperature,
        "SELECT c/uid/value, o/data[at0002]/events[at0003]/time/value, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/normal_status/code_string, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude_status, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/precision \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_temperature.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0002]/events[at0003]/time/value DESC LIMIT 1",
    ),
    (
        Vital::Respiration,
        "SELECT c/uid/value, o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/normal_status/code_string, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/units, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude_status, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/precision \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.respiration.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 1",
    ),
    (
        Vital::Spo2,
        "SELECT c/uid/value, o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/numerator, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/normal_status/code_string, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/magnitude_status, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/precision \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse_oximetry.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 1",
    ),
    (
        Vital::Consciousness,
        "SELECT c/uid/value, o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/value \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.acvpu.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 1",
    ),
    (
        Vital::News2,
        "SELECT c/uid/value, o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0028]/value/magnitude \
         FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.news2.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 1",
    ),
];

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

/// The entries a query of a record answered, at most as many as were asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entries {
    /// The entries, in the order of the query.
    pub rows: Vec<Entry>,
    /// Whether the record holds more of them than these.
    pub more: bool,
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
                    // NOTE: no specification governs this: our own design; a number is kept as its
                    // JSON text, and a cell that holds neither (an absent node is `null`) is empty.
                    match cell {
                        serde_json::Value::String(text) => {
                            Some(text).filter(|text| !text.is_empty())
                        }
                        serde_json::Value::Number(number) => Some(number.to_string()),
                        _ => None,
                    }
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
    /// Asks the CDR for the status of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/ehr_status`, ITS-REST 1.1.0 EHR API), which it
    /// answers only when the user may read the record and nothing restricts
    /// its processing.
    ///
    /// A query leaves out what it may not serve and says nothing of it, so
    /// this read alone tells a refused record from an empty one. The status is
    /// asked for and not the EHR, whose own read a CDR answers for a record
    /// under a restriction of processing too (GDPR Art. 18).
    ///
    /// It prefers the representation, since a CDR names the code of its
    /// refusal ([`CdrError::refusal`]) to such a request alone.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `403` of a
    /// refused record and the `404` of an unknown one among them, and the
    /// errors of the call.
    pub async fn readable(&self, credential: &Credential, ehr_id: Uuid) -> Result<(), CdrError> {
        let mut request = Request::new(Method::GET, format!("/ehr/{ehr_id}/ehr_status"));
        // NOTE: ITS-REST 1.1.0 overview Requests_and_responses.md: a service adds its error details
        // to the answer of a request with this preference.
        request
            .header("Prefer", "return=representation")
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::OK)
            .await
            .map(drop)
    }

    /// Reads what a page of the record `ehr_id` leads with: its patient-list
    /// row, and since when the record is archived.
    ///
    /// The CDR may answer the row to administrators alone. For anyone it
    /// refuses, `GET /ehr/{ehr_id}` says whether the record is archived, since
    /// AQL answers nothing of archived content and its lists cannot (#8224).
    pub async fn head(&self, credential: &Credential, ehr_id: Uuid) -> Head {
        let row = self.record(credential, ehr_id).await;
        let archived_at = match &row {
            Ok(patient) => patient.as_ref().and_then(|row| row.archived_at.clone()),
            Err(error) if error.refused().is_some() => {
                self.archived_since(credential, ehr_id).await
            }
            Err(_) => None,
        };
        Head { row, archived_at }
    }

    /// Since when the EHR `ehr_id` is archived, as the read of the EHR says.
    async fn archived_since(&self, credential: &Credential, ehr_id: Uuid) -> Option<String> {
        let request = Request::new(Method::GET, format!("/ehr/{ehr_id}"));
        match self
            .answer(&self.api, request, credential, StatusCode::OK)
            .await
        {
            Ok(answer) => answer.header(ARCHIVED_SINCE),
            // NOTE: our own design (#8224), the page draws the refusal of the row already, and
            // this read adds nothing to it when it fails too.
            Err(error) => {
                let failure = error.failure();
                tracing::warn!(read = "EHR", kind = ?failure.kind, status = ?failure.status, "a read of the CDR failed");
                None
            }
        }
    }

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

    /// Runs the record query `aql` over the EHR `ehr_id` and reads its first
    /// `most` rows and whether there are more.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row has no cell, and the errors of
    /// [`Cdr::query`].
    pub async fn entries(
        &self,
        credential: &Credential,
        aql: &str,
        ehr_id: Uuid,
        most: usize,
    ) -> Result<Entries, CdrError> {
        let none = BTreeMap::<&str, String>::new();
        let set = self
            .query(credential, Scope::Record(ehr_id), aql, &none)
            .await?;
        let mut rows = Entry::of(set)?;
        let more = rows.len() > most;
        rows.truncate(most);
        Ok(Entries { rows, more })
    }

    /// Reads the latest reading of each vital sign of the EHR `ehr_id`, in
    /// the order of [`VITALS`]; a vital sign the record holds no reading of
    /// is left out.
    ///
    /// # Errors
    /// Returns the first error of [`Cdr::entries`] among the reads.
    pub async fn vitals(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Vec<(Vital, Entry)>, CdrError> {
        let reads = futures::future::join_all(VITALS.map(|(vital, aql)| async move {
            let entries = self.entries(credential, aql, ehr_id, 1).await?;
            Ok::<_, CdrError>(entries.rows.into_iter().next().map(|entry| (vital, entry)))
        }))
        .await;
        reads.into_iter().filter_map(Result::transpose).collect()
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

    use super::{ALLERGIES, MEDICATION, PROBLEMS, RECENT, RESULTS, VITALS};

    #[test]
    fn every_record_query_parses() {
        for aql in [RECENT, PROBLEMS, MEDICATION, ALLERGIES, RESULTS]
            .into_iter()
            .chain(VITALS.map(|(_, aql)| aql))
        {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The reads and the delete of one record.
//!
//! Its head is [`crate::cdr::record_subject`]'s, the summary's lists are read
//! by AQL over the archetypes they name, and the delete removes the
//! whole EHR (ITS-REST 1.1.0 Admin API, `DELETE /admin/ehr/{ehr_id}`).
//!
//! Each AQL text is a constant here and the EHR id is its one parameter, so
//! the CDR writes every read to its access log against that EHR.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::LazyLock;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use openehr_its::rest::generated::query::ResultSet;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use uuid::Uuid;

use crate::cdr::filed::Heading;
use crate::cdr::lifecycle::Draft;
use crate::cdr::query::Scope;
use crate::cdr::subject::of_the_patient;
use crate::cdr::{Cdr, CdrError, Credential};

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
pub const RECENT: &str = "SELECT c/uid/value, \
     v/lifecycle_state/defining_code/code_string, \
     c/name/value, c/composer, c/context/start_time/value, \
     v/commit_audit/time_committed/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 4";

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
/// symbol, its proportion or the null flavour and reason of its absence, and a
/// magnitude with its `DV_QUANTIFIED.magnitude_status` and its precision.
pub const RESULTS: &str = "SELECT c/uid/value, \
     v/lifecycle_state/defining_code/code_string, \
     o/subject, \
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
     a/items[at0001]/value/normal_range/upper/precision, \
     a/items[at0001]/value/normal_range/lower_included, \
     a/items[at0001]/value/normal_range/upper_included, \
     a/items[at0001]/value/accuracy, \
     a/items[at0001]/value/accuracy_is_percent, \
     a/items[at0001]/null_reason/value, \
     o/data[at0001]/events[at0002]/math_function/defining_code/code_string, \
     o/data[at0001]/events[at0002]/math_function/value, \
     o/data[at0001]/events[at0002]/width/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
     CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.laboratory_test_result.v1] \
     CONTAINS CLUSTER a[openEHR-EHR-CLUSTER.laboratory_test_analyte.v1] \
     WHERE e/ehr_id/value = $ehr_id \
     ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 501";

/// The most steps of orders the viewer reads, one more of which [`STEPS`] asks
/// for.
pub const MOST_STEPS: usize = 1000;

/// The steps that ended or halted an instruction of the record, or set a
/// halted one going again, the latest first.
///
/// An `ACTION` names the instruction it carries out in
/// `instruction_details.instruction_id` and the state it leaves it in in
/// `ism_transition.current_state` (RM 1.2.0 `ehr`, The Standard Instruction
/// State Machine). The states are `528|cancelled|`, `531|aborted|`,
/// `532|completed|` and `533|expired|`, which end it, and `527|postponed|` and
/// `530|suspended|`, which halt it; the transitions `538|restore|`,
/// `546|resume|` and `540|start|` set it going, and a step without a transition
/// (0..1) is read for `245|active|`, `526|planned|` or `529|scheduled|`. An
/// administration (`543|active step|`) changes no state. A step on a medication
/// that names no instruction comes without an id.
pub const STEPS: &str = "SELECT a/instruction_details/instruction_id/id/value, \
     v/lifecycle_state/defining_code/code_string, \
     a/instruction_details/instruction_id/path, \
     a/time/value, \
     a/ism_transition/current_state/defining_code/code_string, \
     a/ism_transition/current_state/value, \
     a/ism_transition/careflow_step/value \
     FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c CONTAINS ACTION a \
     WHERE e/ehr_id/value = $ehr_id \
     AND (a/ism_transition/current_state/defining_code/code_string \
     matches {'527', '528', '530', '531', '532', '533'} \
     OR a/ism_transition/transition/defining_code/code_string \
     matches {'538', '540', '546'} \
     OR (NOT EXISTS a/ism_transition/transition/defining_code/code_string \
     AND a/ism_transition/current_state/defining_code/code_string \
     matches {'245', '526', '529'})) \
     AND (EXISTS a/instruction_details/instruction_id/id/value \
     OR a/archetype_details/archetype_id/value matches {'openEHR-EHR-ACTION.medication.v0', 'openEHR-EHR-ACTION.medication.v1'}) \
     ORDER BY a/time/value DESC LIMIT 1001";

/// A vital sign the summary's strip shows, each read as its latest reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Vital {
    /// Systolic over diastolic (`openEHR-EHR-OBSERVATION.blood_pressure`).
    BloodPressure,
    /// The pulse rate (`openEHR-EHR-OBSERVATION.pulse`).
    Pulse,
    /// The body temperature (`openEHR-EHR-OBSERVATION.body_temperature`).
    Temperature,
    /// The respiration rate (`openEHR-EHR-OBSERVATION.respiration`).
    Respiration,
    /// The oxygen saturation (`openEHR-EHR-OBSERVATION.pulse_oximetry.v1`).
    Spo2,
    /// The level of consciousness (`openEHR-EHR-OBSERVATION.acvpu.v1`).
    Consciousness,
    /// The NEWS2 total score (`openEHR-EHR-OBSERVATION.news2.v1`).
    News2,
}

/// How many of the latest readings of a vital sign [`VITALS`] reads.
pub const READINGS: usize = 10;

/// The query of each vital sign, for its latest readings of the patient.
///
/// An entry about another subject than the record's is no vital sign of the
/// patient ([`of_the_patient`]).
///
/// An archetype is named in each version that keeps these in the same place, so
/// the latest reading is the latest of all of them.
///
/// Each selects the event's time, the value, the normal status it carries
/// (RM 1.2.0 `DV_ORDERED`), its units, for a blood pressure the diastolic
/// value, and the `DV_QUANTIFIED.magnitude_status` and precision of
/// each magnitude. The event's `math_function` and `width` close the row.
pub static VITALS: LazyLock<[(Vital, String); 7]> = LazyLock::new(|| {
    let about = of_the_patient("o");
    [
        (
            Vital::BloodPressure,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0001]/events[at0006]/time/value, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/normal_status/code_string, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/units, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude_status, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/magnitude_status, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/precision, \
         o/data[at0001]/events[at0006]/data[at0003]/items[at0005]/value/precision, \
         o/data[at0001]/events[at0006]/math_function/defining_code/code_string, \
         o/data[at0001]/events[at0006]/math_function/value, \
         o/data[at0001]/events[at0006]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v1 \
         or openEHR-EHR-OBSERVATION.blood_pressure.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0001]/events[at0006]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::Pulse,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0002]/events[at0003]/time/value, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/normal_status/code_string, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude_status, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/precision, \
         o/data[at0002]/events[at0003]/math_function/defining_code/code_string, \
         o/data[at0002]/events[at0003]/math_function/value, \
         o/data[at0002]/events[at0003]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse.v0 \
         or openEHR-EHR-OBSERVATION.pulse.v1 \
         or openEHR-EHR-OBSERVATION.pulse.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0002]/events[at0003]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::Temperature,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0002]/events[at0003]/time/value, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/normal_status/code_string, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude_status, \
         o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/precision, \
         o/data[at0002]/events[at0003]/math_function/defining_code/code_string, \
         o/data[at0002]/events[at0003]/math_function/value, \
         o/data[at0002]/events[at0003]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.body_temperature.v1 \
         or openEHR-EHR-OBSERVATION.body_temperature.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0002]/events[at0003]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::Respiration,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/normal_status/code_string, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/units, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude_status, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/precision, \
         o/data[at0001]/events[at0002]/math_function/defining_code/code_string, \
         o/data[at0001]/events[at0002]/math_function/value, \
         o/data[at0001]/events[at0002]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.respiration.v1 \
         or openEHR-EHR-OBSERVATION.respiration.v2] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::Spo2,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/numerator, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/normal_status/code_string, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/magnitude_status, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0006]/value/precision, \
         o/data[at0001]/events[at0002]/math_function/defining_code/code_string, \
         o/data[at0001]/events[at0002]/math_function/value, \
         o/data[at0001]/events[at0002]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.pulse_oximetry.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::Consciousness,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/value, \
         o/data[at0001]/events[at0002]/math_function/defining_code/code_string, \
         o/data[at0001]/events[at0002]/math_function/value, \
         o/data[at0001]/events[at0002]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.acvpu.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 10"
            ),
        ),
        (
            Vital::News2,
            format!(
                "SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, o/subject, \
         o/data[at0001]/events[at0002]/time/value, \
         o/data[at0001]/events[at0002]/data[at0003]/items[at0028]/value/magnitude, \
         o/data[at0001]/events[at0002]/math_function/defining_code/code_string, \
         o/data[at0001]/events[at0002]/math_function/value, \
         o/data[at0001]/events[at0002]/width/value \
         FROM EHR e CONTAINS VERSION v CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.news2.v1] \
         WHERE e/ehr_id/value = $ehr_id \
         AND {about} \
         ORDER BY o/data[at0001]/events[at0002]/time/value DESC LIMIT 10"
            ),
        ),
    ]
});

/// One row of a summary's list: the composition that holds it and its text
/// cells in the order the query selects them.
#[derive(Clone, PartialEq)]
pub struct Entry {
    /// The composition's version id.
    pub composition: Option<String>,
    /// Whether its version is a draft, `None` for a finished one.
    pub draft: Option<Draft>,
    /// Whom the entry is about, `None` for a row that is no entry.
    pub subject: Option<PartyProxy>,
    /// Who composed the composition, `None` for a row whose query does not ask.
    pub composer: Option<PartyProxy>,
    /// The text of each further cell, `None` where it is empty or no text.
    pub cells: Vec<Option<String>>,
    /// The sections around the entry, `None` where they were not read.
    pub headings: Option<Vec<Heading>>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entry")
            .field("cells", &self.cells.len())
            .finish_non_exhaustive()
    }
}

/// The entries a query of a record answered, at most as many as were asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Entries {
    /// The entries, in the order of the query.
    pub rows: Vec<Entry>,
    /// Whether the record holds more of them than these.
    pub more: bool,
}

/// Takes the column `column` out of `set`: the party of each row.
///
/// # Errors
/// Returns [`CdrError::Shape`] for a row that holds no party the reference
/// model knows there.
pub(super) fn parties(set: &mut ResultSet, column: usize) -> Result<Vec<PartyProxy>, CdrError> {
    set.rows
        .iter_mut()
        .map(|row| {
            if row.len() <= column {
                return Err(CdrError::Shape);
            }
            serde_json::from_value(row.remove(column)).map_err(|_unread| CdrError::Shape)
        })
        .collect()
}

impl Entry {
    /// The entries of `set`, one per row, whose second column is the lifecycle
    /// state of the version that holds each.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a row without a state, which could be a
    /// draft and is never drawn as finished, and for a party that the reference
    /// model does not know.
    pub fn of(set: ResultSet) -> Result<Vec<Self>, CdrError> {
        set.rows
            .into_iter()
            .map(|mut row| {
                let composer = row
                    .iter_mut()
                    .find(|cell| {
                        let class = cell.get("_type");
                        class.is_some_and(|class| {
                            class
                                .as_str()
                                .is_some_and(|class| class.starts_with("PARTY_"))
                        })
                    })
                    .map(std::mem::take)
                    .map(serde_json::from_value)
                    .transpose()
                    .map_err(|_unread| CdrError::Shape)?;
                let mut cells = row.into_iter().map(|cell| {
                    // NOTE: no specification governs this: our own design; a number and a
                    // boolean are kept as their JSON text, and a cell that holds neither (an absent node is `null`) is empty.
                    match cell {
                        serde_json::Value::String(text) => {
                            Some(text).filter(|text| !text.is_empty())
                        }
                        serde_json::Value::Number(number) => Some(number.to_string()),
                        serde_json::Value::Bool(flag) => Some(flag.to_string()),
                        _ => None,
                    }
                });
                let composition = cells.next().ok_or(CdrError::Shape)?;
                let draft = Draft::of(cells.next().flatten().as_deref())?;
                Ok(Self {
                    composition,
                    draft,
                    subject: None,
                    composer,
                    cells: cells.collect(),
                    headings: None,
                })
            })
            .collect()
    }

    /// The rows of `set`, whose third column is each entry's subject.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for a row that holds no subject the
    /// reference model knows, and the errors of [`Entry::of`].
    pub(super) fn about(mut set: ResultSet) -> Result<Vec<Self>, CdrError> {
        let subjects = parties(&mut set, 2)?;
        let mut rows = Self::of(set)?;
        for (row, subject) in rows.iter_mut().zip(subjects) {
            row.subject = Some(subject);
        }
        Ok(rows)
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

    /// Runs the record query `aql` over the EHR `ehr_id` and reads its first
    /// `most` rows and whether there are more.
    ///
    /// # Errors
    /// Returns the errors of [`Entry::of`] and of [`Cdr::query`].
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

    /// Runs the query `aql` over the entries of the EHR `ehr_id`, whose third
    /// column is each entry's subject, as [`Cdr::entries`].
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] when a row holds no subject the reference
    /// model knows (RM 1.2.0 `ENTRY.subject` is mandatory), since an entry
    /// that does not say whom it is about is never drawn as the patient's,
    /// and the errors of [`Cdr::query`].
    pub async fn clinical(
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
        let mut rows = Entry::about(set)?;
        let more = rows.len() > most;
        rows.truncate(most);
        Ok(Entries { rows, more })
    }

    /// Reads the latest readings of each vital sign of the patient of the EHR
    /// `ehr_id`, newest first, in the order of [`VITALS`]; a vital sign the
    /// record holds no reading of is left out.
    ///
    /// # Errors
    /// Returns the first error of [`Cdr::entries`] among the reads.
    pub async fn vitals(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Vec<(Vital, Vec<Entry>)>, CdrError> {
        let reads = futures::future::join_all(VITALS.iter().map(|(vital, aql)| async move {
            let read = self.clinical(credential, aql, ehr_id, READINGS).await?;
            Ok::<_, CdrError>((!read.rows.is_empty()).then_some((*vital, read.rows)))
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

    use super::{RECENT, RESULTS, STEPS, VITALS};

    #[test]
    fn every_record_query_parses() {
        for aql in [RECENT, RESULTS, STEPS]
            .into_iter()
            .chain(VITALS.iter().map(|(_, aql)| aql.as_str()))
        {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }
}

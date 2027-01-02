// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why a refused message is not applied again once a later one names its patients, and how
//! each of them gets their news all the same (#8865, #8872).
//!
//! Some patients of the message may be in no later one, and applying it for them alone
//! would part what it ties. What the Registry states now has their news too, so the answer
//! says of each patient whether the reading back reaches them or the Registry has to
//! announce them. PMIR 1.6.0 §2:3.93.4.1.3 leaves the Consumer's handling to its
//! capabilities: our own design.

use sqlx::PgConnection;

use crate::error::ServiceError;
use crate::storage::error::StorageError;

/// A patient of a refused message: their `Patient.id`, whether the reading back reads them,
/// and the newest message after it that names them, with its state.
type Row = (String, bool, Option<String>, Option<String>);

/// The patients of a refused message, as what was received after it leaves them.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Overtaken(Vec<Row>);

/// What of the patients of the message at the place `sequence` later messages name; `None`
/// when none names any, so it can be applied.
///
/// # Errors
/// [`StorageError::Database`] on a driver failure.
pub(super) async fn of(
    conn: &mut PgConnection,
    sequence: i64,
    patients: &[String],
) -> Result<Option<Overtaken>, StorageError> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT p.pix, EXISTS (SELECT 1 FROM pmir_identity i WHERE i.pix_id = p.pix \
                  AND (i.person_id IS NOT NULL OR i.merged_into IS NOT NULL)) \
               OR EXISTS (SELECT 1 FROM pmir_number_claim c WHERE c.pix_id = p.pix), \
             later.message_id, later.state \
         FROM unnest($2::text[]) p (pix) LEFT JOIN LATERAL ( \
           SELECT m.message_id, m.state FROM pmir_message m \
           WHERE m.state <> 'received' AND m.sequence > $1 AND m.identities && ARRAY[p.pix] \
             AND m.message_id NOT LIKE 'shared-person-%' \
           ORDER BY m.sequence DESC, m.part LIMIT 1) later ON true \
         ORDER BY p.pix",
    )
    .bind(sequence)
    .bind(patients)
    .fetch_all(&mut *conn)
    .await?;
    let overtaken = rows.iter().any(|(.., later, _)| later.is_some());
    Ok(overtaken.then_some(Overtaken(rows)))
}

/// The patients `of` in one line.
fn named(of: &[&Row]) -> String {
    let ids: Vec<&str> = of.iter().map(|(pix, ..)| pix.as_str()).collect();
    ids.join(", ")
}

/// How the patients `of` are worked in anew.
fn anew(of: &[&Row]) -> String {
    let (read, announced): (Vec<&Row>, Vec<&Row>) = of.iter().partition(|(_, tied, ..)| *tied);
    let mut ways = Vec::new();
    if !read.is_empty() {
        ways.push(format!("`ferroehr pmir read-back` reads {}", named(&read)));
    }
    if !announced.is_empty() {
        ways.push(format!(
            "have the Registry announce {} again",
            named(&announced)
        ));
    }
    ways.join(", and ")
}

impl Overtaken {
    /// The conflict of a retry of `message_id`: who is overtaken and by what, and the steps
    /// for each patient.
    pub(super) fn refuses(&self, message_id: &str) -> ServiceError {
        let in_state = |state: Option<&str>| -> Vec<&Row> {
            let rows = self.0.iter();
            rows.filter(|(.., of)| of.as_deref() == state).collect()
        };
        let by: Vec<String> = self
            .0
            .iter()
            .filter_map(|(pix, _, later, state)| {
                Some(format!("{pix} in {}, {}", later.as_ref()?, state.as_ref()?))
            })
            .collect();
        let mut steps = Vec::new();
        let again = in_state(Some("refused"));
        let mut first: Vec<&str> = again
            .iter()
            .filter_map(|(.., later, _)| later.as_deref())
            .collect();
        first.sort_unstable();
        first.dedup();
        if !first.is_empty() {
            steps.push(format!(
                "retry {} first, and when it is refused again, {}",
                first.join(", "),
                anew(&again)
            ));
        }
        let settled = in_state(Some("settled"));
        if !settled.is_empty() {
            steps.push(format!(
                "the later message was not applied: {}",
                anew(&settled)
            ));
        }
        let others = in_state(None);
        if !others.is_empty() {
            steps.push(format!(
                "{message_id} names somebody else too, whose news is not applied: {}",
                anew(&others)
            ));
        }
        steps.push(format!("settle {message_id} only after that"));
        let steps: Vec<String> = (1..)
            .zip(steps)
            .map(|(at, step)| format!("{at}. {step}"))
            .collect();
        ServiceError::conflict(format!(
            "a message received after the ITI-93 message {message_id} names a patient of it, and \
             applying {message_id} now could put back what changed since ({}). To go on: {}",
            by.join("; "),
            steps.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Overtaken, Row};

    fn row(pix: &str, tied: bool, later: Option<(&str, &str)>) -> Row {
        let text = |text: &str| text.to_owned();
        let (id, state) = later.unzip();
        (text(pix), tied, id.map(text), state.map(text))
    }

    #[test]
    fn each_patient_is_named_with_what_to_do() {
        let overtaken = Overtaken(vec![
            row("a", true, Some(("l1", "applied"))),
            row("b", true, Some(("l2", "refused"))),
            row("c", false, Some(("l3", "settled"))),
            row("d", true, None),
            row("e", false, None),
        ]);
        let told = overtaken.refuses("old").to_string();
        let (_, told) = told.split_once('(').expect("who is overtaken");
        assert_eq!(
            told,
            "a in l1, applied; b in l2, refused; c in l3, settled). To go on: 1. retry l2 first, \
             and when it is refused again, `ferroehr pmir read-back` reads b; 2. the later \
             message was not applied: have the Registry announce c again; 3. old names somebody \
             else too, whose news is not applied: `ferroehr pmir read-back` reads d, and have \
             the Registry announce e again; 4. settle old only after that"
        );
    }

    #[test]
    fn a_message_whose_patients_stand_as_later_applied_is_settled() {
        let overtaken = Overtaken(vec![row("a", true, Some(("l1", "applied")))]);
        let told = overtaken.refuses("old").to_string();
        assert!(
            told.ends_with("To go on: 1. settle old only after that"),
            "{told}"
        );
    }
}

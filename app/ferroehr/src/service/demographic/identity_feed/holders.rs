// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose the other identifiers of a `PERSON` are that the feed has tied to nobody.
//!
//! Such a `PERSON` is found by an identifier the Registry gives a patient, and the
//! store does not know whether what else it carries is an old number of theirs or
//! somebody else's. The Registry knows: each such identifier is looked up there
//! (ITI-78, PDQm 3.2.0 §2:3.78.4.1) after the message is confirmed and before the
//! apply takes its lock. Nobody or the patient themselves leaves the `PERSON` theirs,
//! another patient closes it, and without an answer the message waits. ITI-83 takes
//! one identifier in a request too (PIXm 3.1.0 §2:3.83.4.1.2.1), so each is a request
//! of its own. No specification governs this: our own design.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use ihe_iti::pdqm::error::PdqmError;
use ihe_iti::pdqm::matches::MatchedPatient;
use ihe_iti::pmir::feed::PatientIdentity;
use sqlx::PgConnection;

use super::owner::{self, Announced};
use super::plan::Row;
use super::read_back::{ReadBackError, unreadable};
use super::receive::{Answer, state};
use super::subscribe::Subscription;
use super::{ChangeKind, FeedEvent};
use crate::service::FerroEhrService;

/// The most identifiers of one `PERSON` that are looked up; one with more stays
/// closed until an operator has looked at it.
const LOOKED_UP: usize = 16;

/// The patients the Registry names for the identifiers it was asked about, each as
/// the one who stands for them there.
///
/// `Debug` shows how many it was asked about and never an identifier.
#[derive(Clone, Default)]
pub(super) struct Holders(BTreeMap<(String, String), BTreeSet<String>>);

impl fmt::Debug for Holders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Holders")
            .field("asked", &self.0.len())
            .finish_non_exhaustive()
    }
}

impl Holders {
    /// Whether the identifier of `row` may be of another patient than `pix`: the
    /// Registry names one, or was not asked.
    pub(super) fn may_be_anothers(&self, row: &Row, pix: &str) -> bool {
        self.0
            .get(&(row.issuer.clone(), row.value.clone()))
            .is_none_or(|patients| patients.iter().any(|patient| patient != pix))
    }
}

/// Who has an identifier at the Registry.
#[derive(Default)]
pub(super) struct Holding {
    /// The patients it gives it, a merged one as its last survivor.
    pub(super) patients: BTreeSet<String>,
    /// Whether it knows the domain of the identifier: one that does not has given it to nobody.
    pub(super) domain_known: bool,
}

impl FerroEhrService {
    /// Whose the identifiers are that `events` leave unexplained on the `PERSON`s of
    /// nobody they would tie a patient to; `None` when an answer of the Registry does
    /// not read. A `PERSON` is not asked about further once one is another patient's.
    ///
    /// # Errors
    /// A [`ReadBackError`] when the Registry or the store does not answer.
    pub(super) async fn pmir_holders(
        &self,
        conn: &mut PgConnection,
        registry: &Subscription,
        events: &[FeedEvent],
    ) -> Result<Option<Holders>, ReadBackError> {
        let mut holders = Holders::default();
        for event in events {
            if matches!(
                event.kind,
                ChangeKind::Delete | ChangeKind::Unanswered | ChangeKind::Approved
            ) {
                continue;
            }
            let own = owner::stands_for(events, &event.id);
            let announced = Announced::by(event, events, &holders);
            for rows in owner::unexplained(conn, announced).await? {
                for row in rows.into_iter().take(LOOKED_UP) {
                    let asked = holders.0.entry((row.issuer.clone(), row.value.clone()));
                    if let Entry::Vacant(asked) = asked {
                        let Some(holding) = self.patients_with(registry, &row).await? else {
                            return Ok(None);
                        };
                        asked.insert(holding.patients);
                    }
                    if holders.may_be_anothers(&row, own) {
                        break;
                    }
                }
            }
        }
        Ok(Some(holders))
    }

    /// The patients the Registry gives the identifier of `row`, a merged one as its
    /// last survivor; `None` when the answer does not read or is not whole.
    pub(super) async fn patients_with(
        &self,
        registry: &Subscription,
        row: &Row,
    ) -> Result<Option<Holding>, ReadBackError> {
        let found = match registry.patients_with(&row.issuer, &row.value).await {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(Some(Holding::default())),
            Err(error @ PdqmError::Malformed(_)) => {
                unreadable(&error);
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        if usize::try_from(found.total()).map_or(true, |total| total > found.patients().len()) {
            return Ok(None);
        }
        let mut patients = BTreeSet::new();
        for patient in found.patients() {
            let Some(stands) = self.standing_patient(registry, patient).await? else {
                return Ok(None);
            };
            patients.insert(stands);
        }
        Ok(Some(Holding {
            patients,
            domain_known: true,
        }))
    }

    /// The `Patient.id` of who stands for `found` at the Registry, of which nothing
    /// else is kept.
    async fn standing_patient(
        &self,
        registry: &Subscription,
        found: &MatchedPatient,
    ) -> Result<Option<String>, ReadBackError> {
        let identity = match PatientIdentity::read(0, found.patient()) {
            Ok(identity) => identity,
            Err(error) => {
                unreadable(&error);
                return Ok(None);
            }
        };
        let survivor = match state(&identity, self.pmir_kept()) {
            Answer::Stands(event) => event.replaced_by,
            Answer::NotInUse | Answer::Unreadable => None,
        };
        let Some(survivor) = survivor else {
            return Ok(found.patient().id.clone());
        };
        let mut line = Vec::new();
        let whole = self.follow(registry, survivor, &mut line).await?;
        Ok(line.pop().filter(|_| whole).map(|event| event.id))
    }
}

#[cfg(test)]
mod tests {
    use super::Holders;
    use crate::service::demographic::identity_feed::plan::Row;

    fn row(value: &str) -> Row {
        Row {
            issuer: "urn:oid:2.999.4.1".to_owned(),
            value: value.to_owned(),
            identifier_type: String::new(),
        }
    }

    #[test]
    fn an_identifier_is_theirs_only_by_an_answer_that_names_nobody_else() {
        let mut holders = Holders::default();
        for (value, patients) in [
            ("nobodys", vec![]),
            ("own", vec!["a"]),
            ("anothers", vec!["b"]),
            ("of-both", vec!["a", "b"]),
        ] {
            holders.0.insert(
                ("urn:oid:2.999.4.1".to_owned(), value.to_owned()),
                patients.into_iter().map(str::to_owned).collect(),
            );
        }
        for (value, anothers) in [
            ("nobodys", false),
            ("own", false),
            ("anothers", true),
            ("of-both", true),
            ("not-asked", true),
        ] {
            assert_eq!(
                holders.may_be_anothers(&row(value), "a"),
                anothers,
                "{value}"
            );
        }
        assert_eq!(format!("{holders:?}"), "Holders { asked: 4, .. }");
    }
}

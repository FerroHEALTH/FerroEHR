// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records of the patients a merge, or a pseudonym, that waits for an administrator
//! keeps apart (#8877): documents of one of them can be missing in the record of the other.
//!
//! No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::super::waiting::kept_apart;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::storage::record_doubt::{Doubt, Standing};

impl FerroEhrService {
    /// The records of each patient of what waits, as whoever opens one is told of it. Each
    /// takes documents and opens as before.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn doubts_of_waiting(&self) -> Result<Vec<Doubt>, ServiceError> {
        let waits = {
            let mut conn = acquire(&self.demographic_pool).await?;
            kept_apart(&mut conn).await?
        };
        let persons: BTreeSet<Uuid> = waits.iter().flat_map(|one| one.persons.clone()).collect();
        if persons.is_empty() {
            return Ok(Vec::new());
        }
        let persons: Vec<Uuid> = persons.into_iter().collect();
        let mut owners: BTreeMap<Uuid, Vec<(String, String)>> = BTreeMap::new();
        for (subject, person) in self.subject_references(&persons).await? {
            let subject = (subject.namespace, subject.id);
            owners.entry(person).or_default().push(subject);
        }
        let mut doubts = Vec::new();
        for one in waits {
            let theirs = one.persons.iter().filter_map(|person| owners.get(person));
            let pseudonym = one.namespace.zip(one.value);
            for (namespace, value) in theirs.flatten().chain(&pseudonym) {
                doubts.push(Doubt {
                    question: one.id,
                    namespace: namespace.clone(),
                    value: value.to_lowercase(),
                    standing: Standing::Own,
                    since: one.since.to_jiff(),
                });
            }
        }
        Ok(doubts)
    }
}

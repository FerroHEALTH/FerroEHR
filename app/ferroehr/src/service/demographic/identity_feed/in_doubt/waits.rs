// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The records of the patients a merge, or a pseudonym, that waits for an administrator
//! keeps apart (#8877): documents of one of them can be missing in the record of the other.
//!
//! No specification governs it: our own design (PMIR 1.6.0 §2:3.93.4.1.3).

use std::collections::{BTreeMap, BTreeSet};

use uuid::Uuid;

use super::super::waiting::{KeptApart, kept_apart};
use super::sorting::REGISTER;
use crate::db::acquire::acquire;
use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::storage::access_projection::EhrSubject;
use crate::storage::record_doubt::{Doubt, Standing};
use crate::storage::subject_ehrs::ehrs_of_subjects;
use crate::system_log::event::EventActionCode;

impl FerroEhrService {
    /// The records of each patient of what waits, as whoever opens one is told of it. Each
    /// takes documents and opens as before.
    ///
    /// # Errors
    /// [`ServiceError`] when the store does not answer.
    pub(super) async fn doubts_of_waiting(&self) -> Result<Vec<Doubt>, ServiceError> {
        let waits = self.kept_apart().await?;
        let owners = self.references_of(&waits).await?;
        let mut doubts = Vec::new();
        for one in waits {
            let theirs = one.persons.iter().filter_map(|person| owners.get(person));
            for subject in theirs.flatten().chain(&one.pseudonym()) {
                doubts.push(Doubt {
                    question: one.id,
                    namespace: subject.namespace.clone(),
                    value: subject.id.to_lowercase(),
                    standing: Standing::Own,
                    since: one.since.to_jiff(),
                });
            }
        }
        Ok(doubts)
    }

    /// The records a merge, or a pseudonym, that waits would put beside those of the `PERSON`
    /// `party`, each once. They stay when that `PERSON` is erased, and nothing here names them
    /// together after it. Each is recorded as read.
    ///
    /// # Errors
    /// [`ServiceError`] when a store does not answer or the access trail takes no record.
    pub async fn records_beside(&self, party: VoId) -> Result<BTreeSet<EhrId>, ServiceError> {
        let mut waits = self.kept_apart().await?;
        waits.retain(|one| one.persons.contains(&party.0));
        let owners = self.references_of(&waits).await?;
        let others = owners.iter().filter(|(person, _)| **person != party.0);
        let mut subjects: Vec<EhrSubject> = others.flat_map(|(_, theirs)| theirs.clone()).collect();
        subjects.extend(waits.iter().filter_map(KeptApart::pseudonym));
        let records = ehrs_of_subjects(&self.pool, &subjects).await?;
        let records: BTreeSet<EhrId> = records.into_iter().map(|(_, ehr)| ehr).collect();
        for record in &records {
            self.emit_mark_access(EventActionCode::Read, *record, None, REGISTER)
                .await?;
        }
        Ok(records)
    }

    /// Everything that waits.
    async fn kept_apart(&self) -> Result<Vec<KeptApart>, ServiceError> {
        let mut conn = acquire(&self.demographic_pool).await?;
        Ok(kept_apart(&mut conn).await?)
    }

    /// The subject references of each `PERSON` of `waits`.
    async fn references_of(
        &self,
        waits: &[KeptApart],
    ) -> Result<BTreeMap<Uuid, Vec<EhrSubject>>, ServiceError> {
        let persons: BTreeSet<Uuid> = waits.iter().flat_map(|one| one.persons.clone()).collect();
        let persons: Vec<Uuid> = persons.into_iter().collect();
        let mut owners: BTreeMap<Uuid, Vec<EhrSubject>> = BTreeMap::new();
        if !persons.is_empty() {
            for (subject, person) in self.subject_references(&persons).await? {
                owners.entry(person).or_default().push(subject);
            }
        }
        Ok(owners)
    }
}

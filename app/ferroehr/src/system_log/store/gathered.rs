// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A store's gathered writers (#5770, #7677): the access-log entries'
//! writer, and the writer of the system records that one batched insert
//! writes, so a request that records either takes no audit connection of its
//! own. No specification governs it: our own design.

#[cfg(feature = "fhir")]
use std::sync::{Arc, OnceLock};

#[cfg(feature = "fhir")]
use tokio::sync::{mpsc, oneshot};
#[cfg(feature = "fhir")]
use uuid::Uuid;

#[cfg(feature = "fhir")]
use super::AuditStore;
#[cfg(feature = "fhir")]
use super::intake::Chains;
use super::writers::Pinned;
use super::{AuditRecord, RecordEnd};
#[cfg(feature = "fhir")]
use crate::db::acquire::{acquire, handoff};
#[cfg(feature = "fhir")]
use crate::system_log::AuditError;

#[cfg(feature = "fhir")]
/// The most system records one gathered statement takes.
const GATHER_MAX: usize = 512;

#[cfg(feature = "fhir")]
/// How many system-record jobs may wait before a request waits to queue.
const QUEUE: usize = 4096;

#[cfg(feature = "fhir")]
/// What one gathered write answers a job.
type Written = Result<(Vec<Uuid>, Chains), Arc<AuditError>>;

#[cfg(feature = "fhir")]
/// A store's gathered writers, each started on first use.
#[derive(Debug, Default)]
pub(super) struct Gathered {
    /// The access-log entries' writer.
    pub(super) entries: crate::access_log::intake::gathering::Gathered,
    system: OnceLock<mpsc::Sender<Job>>,
}

#[cfg(feature = "fhir")]
/// One request's system records waiting for the gathered write.
struct Job {
    store: AuditStore,
    records: Vec<AuditRecord>,
    /// One retention end per record, or none.
    ends: Vec<RecordEnd>,
    done: oneshot::Sender<Written>,
}

/// Whether `records` are system records under one policy, written by the
/// one batched insert, which is atomic and durable on its own with
/// `synchronous_commit` on, so they need no transaction (#6633).
pub(super) fn one_statement(writing: &Pinned, records: &[AuditRecord]) -> bool {
    #[cfg(feature = "fhir")]
    let entries = records.iter().any(|record| {
        record.entry.is_some() || crate::access_log::entry::writes_entry(&record.event)
    });
    #[cfg(not(feature = "fhir"))]
    let entries = false;
    !entries && writing.runs(records).len() == 1
}

#[cfg(feature = "fhir")]
impl Gathered {
    /// Writers not yet started, the entries' writing as `gathering` sets.
    pub(super) fn new(gathering: crate::access_log::intake::gathering::Gathering) -> Self {
        Self {
            entries: crate::access_log::intake::gathering::Gathered::new(gathering),
            system: OnceLock::new(),
        }
    }

    /// Writes `records`, which [`one_statement`] writes, with their `ends`
    /// in the next gathered statement of `store`'s system writer; the
    /// request gives back the connections it keeps before it waits.
    ///
    /// # Errors
    /// [`AuditError::SystemGathered`] when the gathered write fails or the
    /// writer stopped.
    pub(super) async fn system(
        &self,
        store: &AuditStore,
        records: Vec<AuditRecord>,
        ends: &[RecordEnd],
    ) -> Result<(Vec<Uuid>, Chains), AuditError> {
        let jobs = self.system.get_or_init(|| {
            let (jobs, queue) = mpsc::channel(QUEUE);
            tokio::spawn(gather(queue));
            jobs
        });
        let (done, answer) = oneshot::channel();
        let job = Job {
            store: store.clone(),
            records,
            ends: ends.to_vec(),
            done,
        };
        handoff(async {
            jobs.send(job)
                .await
                .map_err(|_stopped| AuditError::SystemGathered(None))?;
            match answer.await {
                Ok(written) => written.map_err(|failed| AuditError::SystemGathered(Some(failed))),
                Err(_) => Err(AuditError::SystemGathered(None)),
            }
        })
        .await
    }
}

#[cfg(feature = "fhir")]
/// The system writer's loop, until every sender is gone: it takes what
/// waits, up to [`GATHER_MAX`] records, and writes it.
async fn gather(mut queue: mpsc::Receiver<Job>) {
    while let Some(first) = queue.recv().await {
        let mut count = first.records.len();
        let mut jobs = vec![first];
        while count < GATHER_MAX {
            let Ok(job) = queue.try_recv() else {
                break;
            };
            count = count.saturating_add(job.records.len());
            jobs.push(job);
        }
        write_jobs(jobs).await;
    }
}

#[cfg(feature = "fhir")]
/// Writes `jobs` in one statement when their records stay under one policy,
/// and each on its own otherwise or when the database refused the gathered
/// statement, which then committed nothing; answers each job by its own
/// outcome.
async fn write_jobs(jobs: Vec<Job>) {
    let Some(store) = jobs.first().map(|job| job.store.clone()) else {
        return;
    };
    let writing = store.writing.pin();
    let ended = jobs.iter().all(|job| job.ends.len() == job.records.len());
    let mut records = Vec::new();
    let mut ends = Vec::new();
    let mut counts = Vec::with_capacity(jobs.len());
    let mut answers = Vec::with_capacity(jobs.len());
    for job in jobs {
        counts.push(job.records.len());
        records.extend(job.records);
        answers.push((job.store, job.ends, job.done));
    }
    if ended {
        ends.extend(answers.iter().flat_map(|(_, own, _)| own.iter().copied()));
    }
    if answers.len() > 1
        && (ended || answers.iter().all(|(_, own, _)| own.is_empty()))
        && one_statement(&writing, &records)
    {
        match write(&store, &writing, records.clone(), &ends).await {
            Ok((ids, chains)) => {
                let mut ids = ids.into_iter();
                for ((_, _, done), count) in answers.into_iter().zip(counts) {
                    // NOTE: our own design (#5770), a request that stopped waiting needs no answer.
                    let _gone = done.send(Ok((ids.by_ref().take(count).collect(), chains)));
                }
                return;
            }
            Err(AuditError::Store(sqlx::Error::Database(refused))) => {
                tracing::warn!(requests = answers.len(), error = %refused, "the gathered system-record write was refused; writing each request on its own");
            }
            Err(failed) => {
                let failed = Arc::new(failed);
                for (_, _, done) in answers {
                    // NOTE: our own design (#5770), a request that stopped waiting needs no answer.
                    let _gone = done.send(Err(Arc::clone(&failed)));
                }
                return;
            }
        }
    }
    let mut rest = records.into_iter();
    for ((own_store, own_ends, done), count) in answers.into_iter().zip(counts) {
        let own: Vec<AuditRecord> = rest.by_ref().take(count).collect();
        let pinned = own_store.writing.pin();
        let written = write(&own_store, &pinned, own, &own_ends)
            .await
            .map_err(Arc::new);
        // NOTE: our own design (#5770), a request that stopped waiting needs no answer.
        let _gone = done.send(written);
    }
}

#[cfg(feature = "fhir")]
/// Writes `records` with their `ends` by the one batched insert on a
/// connection of `store`'s pool.
async fn write(
    store: &AuditStore,
    writing: &Pinned,
    records: Vec<AuditRecord>,
    ends: &[RecordEnd],
) -> Result<(Vec<Uuid>, Chains), AuditError> {
    let mut conn = acquire(&store.pool).await?;
    store.take_in(&mut conn, writing, records, ends, None).await
}

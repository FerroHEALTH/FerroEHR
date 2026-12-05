// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The publication of the access log's checkpoints outside the database
//! (#5704).
//!
//! A copy of the checkpoints kept where a database writer cannot write shows a
//! removal of the newest entries with the checkpoints that seal them: the log
//! does not reach the newest published checkpoint. One run per [`INTERVAL`]
//! writes the newest checkpoint, when it is newer than the last one published,
//! as its own file, created once and never rewritten, so the directory can sit
//! on write-once storage. Replicas publish the same checkpoints under the same
//! names. The same JSON is deposited with an external witness when one is
//! configured ([`crate::access_log::witness`], #7059); a checkpoint counts as
//! published once every configured target holds it.
//!
//! No openEHR spec governs log publication: our own design
//! (`docs/specifications/access-log`, semantics §Integrity).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use openehr_rm::draft::access_log::access_log::access_log_checkpoint::AccessLogCheckpoint;
use tokio::io::AsyncWriteExt as _;

use crate::access_log::checkpoint::Checkpoints;
use crate::access_log::store::AccessLogError;
use crate::access_log::witness::{Witness, WitnessError};

/// The time between two publication runs: thirty seconds.
// NOTE: our own design (#5704); the newest entries a run has not published are the ones a removal hides.
pub const INTERVAL: Duration = Duration::from_secs(30);

/// Why a checkpoint could not be published.
#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    /// The checkpoint could not be read from the store, or marked published
    /// there.
    #[error("the newest access-log checkpoint could not be read or marked published")]
    Read(#[source] AccessLogError),
    /// The checkpoint has no JSON form.
    #[error("the access-log checkpoint does not serialise")]
    Serialise(#[source] serde_json::Error),
    /// The file could not be written.
    #[error("the access-log checkpoint could not be written to {path}")]
    Write {
        /// The file.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// A file of the same name holds another checkpoint.
    #[error("{path} already holds another checkpoint at the same sequence")]
    Conflict {
        /// The file.
        path: PathBuf,
    },
    /// The external witness did not hold the checkpoint.
    #[error("the external witness did not hold access-log checkpoint {sequence}")]
    Witness {
        /// The checkpoint's sequence.
        sequence: i64,
        /// Why.
        #[source]
        source: WitnessError,
    },
}

/// The outcome of the last publication run, read by the health indicator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicationState {
    /// No run has finished yet.
    Pending,
    /// The newest checkpoint at the run is published.
    Published {
        /// Its sequence; `None` while the log holds no checkpoint.
        sequence: Option<i64>,
        /// When the run finished.
        at: Timestamp,
    },
    /// The run could not publish.
    Failed {
        /// When the run finished.
        at: Timestamp,
        /// What failed.
        reason: String,
    },
}

/// The publication of this system's checkpoints: where they go and how the
/// last run went.
#[derive(Debug, Clone)]
pub struct Publication {
    directory: Option<PathBuf>,
    witness: Option<Witness>,
    state: Arc<Mutex<PublicationState>>,
    published: Arc<Mutex<Option<i64>>>,
}

impl Publication {
    /// The publication into `directory` and to `witness`; with neither it
    /// publishes nothing.
    #[must_use]
    pub fn new(directory: Option<PathBuf>, witness: Option<Witness>) -> Self {
        Self {
            directory,
            witness,
            state: Arc::new(Mutex::new(PublicationState::Pending)),
            published: Arc::new(Mutex::new(None)),
        }
    }

    /// The directory checkpoints are published to, when one is configured.
    #[must_use]
    pub fn directory(&self) -> Option<&Path> {
        self.directory.as_deref()
    }

    /// The external witness checkpoints are deposited with, when one is
    /// configured.
    #[must_use]
    pub const fn witness(&self) -> Option<&Witness> {
        self.witness.as_ref()
    }

    /// Whether any target is configured, a directory or a witness.
    #[must_use]
    pub const fn publishes(&self) -> bool {
        self.directory.is_some() || self.witness.is_some()
    }

    /// The outcome of the last run.
    #[must_use]
    pub fn state(&self) -> PublicationState {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Publish the newest checkpoint of `checkpoints` when it is newer than
    /// the last one this process published; its sequence, or `None` while
    /// the log holds no checkpoint or no target is configured.
    ///
    /// # Errors
    /// [`PublishError`] when the checkpoint cannot be read or written, a file
    /// of its name holds another checkpoint, or the witness does not hold it.
    pub async fn publish(&self, checkpoints: &Checkpoints) -> Result<Option<i64>, PublishError> {
        if !self.publishes() {
            return Ok(None);
        }
        let newest = checkpoints.latest(None).await.map_err(PublishError::Read)?;
        let Some(newest) = newest else {
            return Ok(None);
        };
        let already = *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if already.is_some_and(|sequence| sequence >= newest.sequence) {
            return Ok(Some(newest.sequence));
        }
        let text = published_text(&newest)?;
        if let Some(directory) = &self.directory {
            write_once(&file_name(directory, &newest), &text, &newest).await?;
        }
        if let Some(witness) = &self.witness {
            witness
                .deposit(text.as_bytes())
                .await
                .map_err(|source| PublishError::Witness {
                    sequence: newest.sequence,
                    source,
                })?;
        }
        checkpoints
            .mark_published(newest.sequence)
            .await
            .map_err(PublishError::Read)?;
        *self
            .published
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(newest.sequence);
        Ok(Some(newest.sequence))
    }

    /// Run [`Self::publish`] and keep its outcome for the health indicator.
    pub async fn run(&self, checkpoints: &Checkpoints) {
        let outcome = self.publish(checkpoints).await;
        let at = Timestamp::now();
        let state = match outcome {
            Ok(sequence) => {
                tracing::debug!(?sequence, "access-log checkpoint published");
                PublicationState::Published { sequence, at }
            }
            Err(error) => {
                alert(&error);
                PublicationState::Failed {
                    at,
                    reason: health_reason(&error),
                }
            }
        };
        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = state;
    }
}

/// The file `checkpoint` is published as in `directory`: one name per
/// sequence, which sorts in sequence order.
#[must_use]
pub fn file_name(directory: &Path, checkpoint: &AccessLogCheckpoint) -> PathBuf {
    directory.join(format!(
        "access-log-checkpoint-{:020}.json",
        checkpoint.sequence
    ))
}

/// Log a failed run at `ERROR`, with the `alert` field a collector matches:
/// `access_log_witness_contradiction` when the witness holds another
/// checkpoint at the position, `access_log_witness_refused` when it refused
/// the deposit, `access_log_publication_failed` otherwise. No specification
/// governs the field: our own design.
fn alert(error: &PublishError) {
    let kind = match error {
        PublishError::Witness { source, .. } if source.is_contradiction() => {
            "access_log_witness_contradiction"
        }
        PublishError::Witness { source, .. } if source.is_refusal() => "access_log_witness_refused",
        _ => "access_log_publication_failed",
    };
    tracing::error!(
        alert = kind,
        error = %error,
        cause = %source_chain(error),
        "the access-log checkpoint could not be published"
    );
}

/// The causes of `error` below it, joined, so the witness's problem detail
/// reaches the log line.
fn source_chain(error: &PublishError) -> String {
    let mut causes = Vec::new();
    let mut next = std::error::Error::source(error);
    while let Some(cause) = next {
        causes.push(cause.to_string());
        next = cause.source();
    }
    causes.join(": ")
}

/// The reason the health indicator shows for a failed run: the error, the
/// witness's tries and what it answered, without its URL or the credential's
/// endpoint.
fn health_reason(error: &PublishError) -> String {
    match error {
        PublishError::Witness {
            source: source @ WitnessError::Answer { refusal, .. },
            ..
        } => format!("{error}: {source}: {refusal}"),
        PublishError::Witness { source, .. } => format!("{error}: {source}"),
        _ => error.to_string(),
    }
}

/// The published JSON of `checkpoint`: the file's text and the witness's
/// deposit alike.
fn published_text(checkpoint: &AccessLogCheckpoint) -> Result<String, PublishError> {
    let mut text = serde_json::to_string_pretty(checkpoint).map_err(PublishError::Serialise)?;
    text.push('\n');
    Ok(text)
}

/// Write `text`, the JSON of `checkpoint`, as the new file `path`; a file of
/// its name that already holds the same checkpoint is the same publication.
async fn write_once(
    path: &Path,
    text: &str,
    checkpoint: &AccessLogCheckpoint,
) -> Result<(), PublishError> {
    let path = path.to_path_buf();
    let failed = |source| PublishError::Write {
        path: path.clone(),
        source,
    };
    let opened = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .await;
    match opened {
        Ok(mut file) => {
            file.write_all(text.as_bytes()).await.map_err(failed)?;
            file.sync_all().await.map_err(failed)?;
            Ok(())
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let held = tokio::fs::read_to_string(&path).await.map_err(failed)?;
            // NOTE: our own design; a file that does not read as a checkpoint holds another one.
            let same = serde_json::from_str::<AccessLogCheckpoint>(&held)
                .is_ok_and(|held| held == *checkpoint);
            if same {
                Ok(())
            } else {
                Err(PublishError::Conflict { path })
            }
        }
        Err(error) => Err(failed(error)),
    }
}

/// One publication run per `interval`, the first at once.
#[expect(
    clippy::infinite_loop,
    reason = "the publication is a detached background task with no shutdown channel; it ends \
              when the runtime drops the task, as the seal schedule does"
)]
pub async fn scheduled(publication: Publication, checkpoints: Checkpoints, interval: Duration) {
    let mut ticks = tokio::time::interval(interval);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        publication.run(&checkpoints).await;
    }
}

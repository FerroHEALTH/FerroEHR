// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The payload of a [`ServiceError`](super::ServiceError) refusal, and
//! the kinds that tell refusals of one HTTP class apart.
//!
//! No openEHR spec governs the service error model: our own design. A variant
//! of `ServiceError` is one HTTP class; a kind exists only where a caller or a
//! test reads which refusal of that class it got.

use std::borrow::Cow;
use std::sync::Arc;

/// A refusal: what the client reads, which refusal of its class it is, and
/// the failure that caused it.
///
/// The cause is kept out of [`Self::message`] and never interpolated into it:
/// the message reaches response bodies, and a `500`-class body must disclose no
/// internal error value (OWASP REST Security Cheat Sheet §Error handling). It
/// is reachable through [`std::error::Error::source`]
/// ([RFC 0201](https://rust-lang.github.io/rfcs/0201-error-chaining.html)).
#[derive(Debug, Clone)]
pub struct Refusal<K = ()> {
    /// Which refusal of its HTTP class this is.
    pub kind: K,
    /// The client-visible message.
    pub message: String,
    /// The failure this refusal was raised for. `Arc`, because the type is
    /// [`Clone`].
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
}

impl<K> Refusal<K> {
    /// A refusal of `kind` with `message` and no cause.
    #[must_use]
    pub fn new(kind: K, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            source: None,
        }
    }

    /// Attach the failure that caused this refusal, keeping the message, and
    /// therefore the wire body, unchanged.
    #[must_use]
    pub fn with_source(mut self, source: impl std::error::Error + Send + Sync + 'static) -> Self {
        self.source = Some(Arc::new(source));
        self
    }
}

impl<K> std::fmt::Display for Refusal<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

// NOTE: hand-written, because `#[derive(thiserror::Error)]` over an
// `Option<Arc<dyn Error>>` yields the `Arc` wrapper as the source hop
// (<https://docs.rs/thiserror/2.0.18/thiserror/index.html>), not the real cause.
impl<K: std::fmt::Debug> std::error::Error for Refusal<K> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.source {
            Some(source) => Some(&**source),
            None => None,
        }
    }
}

/// The payload of a [`Fault`](super::ServiceError::Fault).
///
/// The message of this `500` reaches the response body, so it is curated
/// text of the raise site and never a driver's `Display`, SQL, a path or a
/// payload value; one that names something names a definition alone
/// ([`fault_naming`](super::ServiceError::fault_naming)). The cause rides [`std::error::Error::source`] only.
#[derive(Debug, Clone)]
pub struct Curated {
    /// The client-visible message.
    pub message: Cow<'static, str>,
    /// The failure this fault was raised for.
    source: Option<Arc<dyn std::error::Error + Send + Sync>>,
    /// The seconds after which a `503` asks for the request again, where its
    /// cause says how long it lasts.
    retry_after: Option<u64>,
}

impl std::fmt::Display for Curated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

// NOTE: hand-written for the reason given on `Refusal`'s impl.
impl std::error::Error for Curated {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.source {
            Some(source) => Some(&**source),
            None => None,
        }
    }
}

/// What a `404` did not find.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Missing {
    /// A version of a versioned object.
    ObjectVersion,
    /// A versioned object, or a resource with no kind of its own.
    VersionedObject,
    /// An EHR.
    Ehr,
    /// A party.
    Party,
    /// A COMPOSITION.
    Composition,
    /// A CONTRIBUTION.
    Contribution,
    /// An archetype or other definition artefact.
    Artefact,
    /// A template.
    Template,
    /// A VERSION.
    Version,
}

/// Which malformed request a `400` refuses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Malformed {
    /// An argument-validity precondition failed.
    Precondition,
    /// The caller's dump/load archive cannot be read as an export archive.
    Archive(ArchiveDefect),
}

/// What a malformed dump/load archive names.
///
/// NOTE: no specification governs dump/load: our own design; the archive is the
/// caller's input, so its defect is a `400` naming the entry, never a fault.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ArchiveDefect {
    /// The entry inside the archive (`manifest.json`, a segment, a blob, or
    /// the container `archive.zip` / `archive.7z`) that is absent, truncated
    /// or does not parse; never a server path.
    Entry(String),
    /// The logical format the manifest declares, which names no
    /// `EXPORT_FORMAT` member.
    Format(String),
}

/// Which state a `409` clashes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Clash {
    /// An EHR with the requested id exists.
    DuplicateEhrId,
    /// An EHR for this subject exists.
    EhrForSubject,
    /// A merge of the patient identity feed nobody confirmed joined the record (#8869).
    Unconfirmed,
    /// Any other state conflict, the storage-classified one included.
    State,
}

/// Which content a `422` refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Invalid {
    /// The content is not a valid RM instance.
    Content,
    /// An archetype.
    Archetype,
    /// A template.
    Template,
}

impl super::ServiceError {
    /// A `500` whose curated `message` reaches the body
    /// ([`Fault`](super::ServiceError::Fault)).
    #[must_use]
    pub fn fault(message: &'static str) -> Self {
        Self::Fault(Curated {
            message: Cow::Borrowed(message),
            source: None,
            retry_after: None,
        })
    }

    /// A [`Fault`](super::ServiceError::Fault) whose message names the
    /// definition that has to be mended, such as a stored archetype.
    #[must_use]
    pub fn fault_naming(
        message: String,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Fault(Curated {
            message: Cow::Owned(message),
            source: Some(Arc::new(source)),
            retry_after: None,
        })
    }

    /// A [`Fault`](super::ServiceError::Fault) that carries the failure
    /// which caused it as its source, never in its message.
    #[must_use]
    pub fn fault_caused(
        message: &'static str,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Fault(Curated {
            message: Cow::Borrowed(message),
            source: Some(Arc::new(source)),
            retry_after: None,
        })
    }

    /// A `503` whose curated `message` reaches the body
    /// ([`Overloaded`](super::ServiceError::Overloaded)), its cause kept
    /// as the source.
    #[must_use]
    pub fn overloaded(
        message: &'static str,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        Self::Overloaded(Curated {
            message: Cow::Borrowed(message),
            source: Some(Arc::new(source)),
            retry_after: None,
        })
    }

    /// This `503` asking for the request again after `seconds`; any other refusal
    /// is unchanged.
    #[must_use]
    pub fn retrying_after(mut self, seconds: u64) -> Self {
        if let Self::Overloaded(curated) = &mut self {
            curated.retry_after = Some(seconds);
        }
        self
    }

    /// The seconds after which a `503` asks for the request again, where its cause
    /// says how long it lasts.
    #[must_use]
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::Overloaded(curated) => curated.retry_after,
            _ => None,
        }
    }

    /// A `503` for a request whose access copy is still older than the store
    /// ([`AccessRefreshing`](super::ServiceError::AccessRefreshing)).
    #[must_use]
    pub fn access_refreshing() -> Self {
        Self::AccessRefreshing(Curated {
            message: Cow::Borrowed(
                "the access state this replica judges requests by is being refreshed; \
                 ask again shortly",
            ),
            source: None,
            retry_after: None,
        })
    }

    /// The client-visible text of this error: a refusal's message, the
    /// rendered violation of a `422`, the joined validation violations, the
    /// curated internal message of a server fault, and the `Display` text of a
    /// malformed read or a timeout.
    #[must_use]
    pub fn message(&self) -> String {
        use super::ServiceError;
        match self {
            ServiceError::NotFound(r) => r.message.clone(),
            ServiceError::BadRequest(r) => r.message.clone(),
            ServiceError::Conflict(r) => r.message.clone(),
            ServiceError::VersionConflict(r)
            | ServiceError::Unrecorded(r)
            | ServiceError::Restricted(r) => r.message.clone(),
            ServiceError::Forbidden(r) => r.message.clone(),
            ServiceError::Fault(f)
            | ServiceError::Overloaded(f)
            | ServiceError::AccessRefreshing(f) => f.message.clone().into_owned(),
            // A server fault's detail is a log record, never client text.
            ServiceError::Internal(_)
            | ServiceError::JsonWrite(_)
            | ServiceError::Signing(_)
            | ServiceError::SigningFailed(_)
            | ServiceError::SigningCanonical(_)
            | ServiceError::Database(_)
            | ServiceError::Acquire(_) => super::INTERNAL_MESSAGE.to_owned(),
            ServiceError::Storage(e) => storage_message(e),
            ServiceError::Unprocessable { violation, .. } => violation.to_string(),
            ServiceError::ValidationFailed(v) => v
                .iter()
                .map(|e| format!("{}: {}", e.path, e.message))
                .collect::<Vec<_>>()
                .join("; "),
            other => other.to_string(),
        }
    }
}

/// The client-visible text of a storage failure, as `classify_storage` words
/// it: a typed conflict names itself, a codec fault and a driver failure read
/// as curated text.
fn storage_message(e: &crate::storage::error::StorageError) -> String {
    use crate::storage::error::{CODEC_MESSAGE, INTERNAL_MESSAGE, JOURNAL_MESSAGE, StorageError};
    match e {
        StorageError::ContributionUidInUse(_)
        | StorageError::TrunkPositionInUse { .. }
        | StorageError::SubjectInUse(_, _) => e.to_string(),
        StorageError::NotAStructureRoot(_)
        | StorageError::MixedArray { .. }
        | StorageError::InvalidRows(_)
        | StorageError::TrunklessContainer { .. }
        | StorageError::BodyDecode(_)
        | StorageError::BodyEncode(_)
        | StorageError::BodyInflate(_)
        | StorageError::BodyText(_) => CODEC_MESSAGE.to_owned(),
        StorageError::Database(_)
        | StorageError::Acquire(_)
        | StorageError::DanglingReference(_)
        | StorageError::FenceKey(_)
        | StorageError::FenceRandom(_) => INTERNAL_MESSAGE.to_owned(),
        StorageError::JournalRefuses => JOURNAL_MESSAGE.to_owned(),
        StorageError::GuardMoved(_) => "the record moved while the write was judged".to_owned(),
    }
}

/// A refusal of the access evaluator: its `refused-*` code and the legal
/// grounds of the controller rules that decided it, empty for any other
/// step.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    /// The `refused-*` code.
    pub code: openehr_rm::draft::access_control::terminology::Refusal,
    /// The legal grounds the deciding rules name.
    pub legal_grounds: Vec<openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText>,
}

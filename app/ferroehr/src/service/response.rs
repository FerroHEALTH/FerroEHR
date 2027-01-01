// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Protocol-adapter response envelope — the typed resource metadata from
//! which the ITS-REST adapter derives `ETag`/`Location`/`Last-Modified`.
//!
//! No openEHR spec governs this — our own design: the service calls
//! return plain values; ITS-REST 1.1.0 mandates the headers (`headers/ETag_*.yaml`,
//! `headers/Location_*.yaml`; `Last-Modified` per the ITS-REST overview,
//! `VERSION.commit_audit.time_committed.value`). This envelope is the seam
//! that carries what the headers need.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): ServiceResponse::body — the hybrid \
              RM/stored/dynamic carrier (commit-seam class)"
)]

use jiff::Timestamp;
use openehr_rm::prelude::ItemTag;
use serde_json::Value;

use crate::storage::ehr_repo::RecordNotices;
use crate::storage::error::StorageError;
use crate::versioning::Kind;
use crate::versioning::notice::CommitNotices;

/// A body with its externalized images back in it, as far as the object store
/// holds them.
#[derive(Debug)]
pub struct Expanded {
    /// The body; a lost image keeps its `uri` and has no `data`.
    pub body: Value,
    /// How many images the object store has lost.
    pub missing: usize,
}

/// Typed metadata about a versioned resource a write/read produced, from
/// which the protocol adapter derives the spec-mandated `ETag`/`Location`
/// headers.
#[derive(Debug, Clone)]
pub struct ResourceMeta {
    /// The owning EHR id (the `Location` path root; the `ETag` value for an
    /// EHR). Empty for EHR-less resources (demographic parties).
    pub ehr_id: String,
    /// The resource's identifier that is both the `ETag` value (quoted) and
    /// the `Location` path tail: an `OBJECT_VERSION_ID` for a versioned
    /// resource, the `ehr_id` for an EHR, or the contribution uid for a
    /// CONTRIBUTION.
    pub uid: String,
    /// The commit time of this version (its audit `time_committed`). Emitted
    /// as the `Last-Modified` response header — SHOULD-present on
    /// `VERSION`/`VERSIONED_OBJECT` responses.
    pub last_modified: Option<Timestamp>,
    /// The distinct origins of the data this response serves (#3212): the
    /// version's `FEEDER_AUDIT` originating systems, or the server that
    /// created it. Empty when the operation serves no version body. The access
    /// log records it (EHDS Annex II 3.2(e)); no header renders it.
    pub origins: Vec<String>,
    /// The template and root archetype ids of the objects this response
    /// served or wrote, which the access record classifies by EHDS priority
    /// category (Annex II 3.2(c), #3621). Empty when the operation served or
    /// wrote no versioned content; no header renders it.
    pub content: Vec<crate::system_log::categories::ContentIds>,
    /// The `ITEM_TAGs` (RM `common.item_tag`) currently associated with this
    /// resource, or `None` when the operation carries no tags. The ITS-REST
    /// adapter renders this into the `openehr-item-tag` /
    /// `openehr-version-item-tag` response headers
    /// (`headers/openehr-item-tag.yaml`,
    /// `headers/openehr-version-item-tag.yaml`).
    ///
    /// No openEHR spec governs this envelope field — our own design: the
    /// service calls return plain values, and this seam carries what the mandated headers
    /// need. The tags are the RM `common.item_tag.ITEM_TAG` type itself.
    pub item_tags: Option<Vec<ItemTag>>,
    /// The served/committed VERSION's own `ITEM_TAG` collection, when it is
    /// distinct from the container's (`openehr-version-item-tag` — overview
    /// §"openehr-item-tag and openehr-version-item-tag": the two headers
    /// address a `VERSIONED_OBJECT` and a specific VERSION within it).
    pub version_item_tags: Option<Vec<ItemTag>>,
    /// Whether the body leaves out what the caller may not read: an
    /// `EHR_ACCESS` without its marking, and with no signature on a version
    /// (`crate::service::ehr::access_view`). The protocol adapter says so in
    /// a response header.
    pub redacted: bool,
    /// The versions a commit wrote that have notices its answer counts; empty
    /// for a read. The protocol adapter counts them in a header and links the
    /// lists of those it serves one of, by the uid here: a COMPOSITION's.
    pub noticed: Vec<(Option<String>, CommitNotices)>,
    /// The directives of the access settings a commit wrote that name a category
    /// of data and cover nothing now, by their place in the settings (#8158).
    pub uncovering: Vec<usize>,
    /// What an answer that opens a record tells of the whole of it; nothing on
    /// any other. The protocol adapter names it in a header.
    pub notices: Option<Box<RecordNotices>>,
}

impl ResourceMeta {
    /// Metadata for a versioned resource: the owning EHR plus the resource
    /// `uid` used as the `ETag` and `Location` tail.
    #[must_use]
    pub fn new(ehr_id: impl Into<String>, uid: impl Into<String>) -> Self {
        Self {
            ehr_id: ehr_id.into(),
            uid: uid.into(),
            last_modified: None,
            origins: Vec::new(),
            content: Vec::new(),
            item_tags: None,
            version_item_tags: None,
            redacted: false,
            noticed: Vec::new(),
            uncovering: Vec::new(),
            notices: None,
        }
    }

    /// Attach what the EHR's row tells of the whole record.
    #[must_use]
    pub fn with_notices(mut self, notices: RecordNotices) -> Self {
        // Next to no record has any, so an answer without them carries a pointer alone.
        self.notices = (notices != RecordNotices::default()).then(|| Box::new(notices));
        self
    }

    /// Attach since when nobody knows which of two patients the EHR a commit wrote into
    /// is of.
    #[must_use]
    pub fn with_doubt(self, since: Option<Timestamp>) -> Self {
        self.with_notices(RecordNotices {
            in_doubt_since: since,
            ..RecordNotices::default()
        })
    }

    /// What the answer tells of the whole record.
    #[must_use]
    pub fn record_notices(&self) -> RecordNotices {
        self.notices.as_deref().copied().unwrap_or_default()
    }

    /// Attach what the commit of `versions` tells its client of them.
    #[must_use]
    pub fn with_noticed<'a>(
        mut self,
        versions: impl IntoIterator<Item = &'a crate::versioning::change::Committed>,
    ) -> Self {
        self.noticed = versions
            .into_iter()
            .filter(|committed| committed.notices != CommitNotices::default())
            .map(|committed| {
                let listed = committed.kind == Kind::Composition;
                (listed.then(|| committed.version_uid()), committed.notices)
            })
            .collect();
        self
    }

    /// Attach the directives a commit wrote that cover nothing now.
    #[must_use]
    pub fn with_uncovering(mut self, directives: Vec<usize>) -> Self {
        self.uncovering = directives;
        self
    }

    /// Mark the body as leaving out what the caller may not read.
    #[must_use]
    pub fn redacted(mut self) -> Self {
        self.redacted = true;
        self
    }

    /// Attach the origins of the data this response serves.
    #[must_use]
    pub fn with_origins(mut self, origins: Vec<String>) -> Self {
        self.origins = origins;
        self
    }

    /// Attach the identifiers of the objects this response serves or writes,
    /// for the access record's category classification.
    #[must_use]
    pub fn with_content(mut self, content: Vec<crate::system_log::categories::ContentIds>) -> Self {
        self.content = content;
        self
    }

    /// Attach the version's commit time.
    #[must_use]
    pub fn with_last_modified(mut self, at: Timestamp) -> Self {
        self.last_modified = Some(at);
        self
    }
}

/// A service response: the RM payload plus optional resource metadata.
///
/// The body is the typed RM value a read or write serves, or a canonical value
/// where `null` means no representation (a logically deleted read, or a
/// resource whose value is not returned); `meta` is present whenever the
/// operation produced or identified a versioned resource.
#[derive(Debug, Clone)]
pub struct ServiceResponse<B = Value> {
    /// The RM payload.
    pub body: B,
    /// Resource metadata for header derivation, if any.
    pub meta: Option<ResourceMeta>,
}

/// A read body: the parsed canonical value, or the stored text verbatim.
#[derive(Debug, Clone)]
pub enum ReadBody {
    /// The parsed canonical value.
    Value(Value),
    /// The stored body's bytes, served verbatim for a JSON accept; a consumer
    /// needing the typed value parses them. Serving them copies nothing.
    RawJson(crate::storage::stored_text::StoredText),
}

impl ReadBody {
    /// Whether the body is the `null` of a logically deleted read.
    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, ReadBody::Value(Value::Null))
    }

    /// The typed value: the parsed representation as-is, or the raw text
    /// parsed on demand.
    ///
    /// # Errors
    /// [`StorageError::BodyInflate`] for a stored gzip member that does not
    /// inflate and [`StorageError::BodyDecode`] for undecodable text: the
    /// stored body is our own rendering, so either is corrupt data, never a
    /// client condition, and callers map it to an internal fault.
    pub fn into_value(self) -> Result<Value, StorageError> {
        match self {
            ReadBody::Value(v) => Ok(v),
            ReadBody::RawJson(text) => {
                crate::telemetry::conversion::record("stored_text_to_value");
                serde_json::from_slice(text.bytes()?).map_err(StorageError::body_decode)
            }
        }
    }
}

/// A [`ServiceResponse`] whose body may still be the stored canonical text
/// (see [`ReadBody`]).
#[derive(Debug, Clone)]
pub struct RawServiceResponse {
    /// The read body, parsed or verbatim.
    pub body: ReadBody,
    /// Resource metadata for header derivation, if any.
    pub meta: Option<ResourceMeta>,
    /// Where a COMPOSITION version's other forms are kept once rendered,
    /// beside a body served as its stored text.
    pub rendered: Option<Box<crate::service::ehr::rendered::RenderSlot>>,
}

impl<B> ServiceResponse<B> {
    /// A response carrying both an RM body and resource metadata.
    #[must_use]
    pub fn new(body: B, meta: ResourceMeta) -> Self {
        Self {
            body,
            meta: Some(meta),
        }
    }

    /// A plain response with a body but no resource metadata.
    #[must_use]
    pub fn plain(body: B) -> Self {
        Self { body, meta: None }
    }
}

impl RawServiceResponse {
    /// The response with its body parsed into a canonical value, for a caller
    /// that edits the body before serving it.
    ///
    /// # Errors
    /// As [`ReadBody::into_value`].
    pub fn into_value_response(self) -> Result<ServiceResponse, StorageError> {
        Ok(ServiceResponse {
            body: self.body.into_value()?,
            meta: self.meta,
        })
    }
}

impl ServiceResponse {
    /// The answer to a write that is stored as `meta` names it: `body`, or
    /// `null` when it cannot be read back.
    ///
    /// It is no `Result`, and takes what is read after the commit as a future
    /// of its own, so nothing that fails there turns the write into an error.
    ///
    /// NOTE: ITS-REST overview, HTTP status codes, `201` is "The request has been fulfilled".
    pub(crate) async fn stored(
        meta: ResourceMeta,
        body: impl Future<Output = Result<Value, crate::error::ServiceError>>,
    ) -> Self {
        let body = body.await.unwrap_or_else(|error| {
            tracing::warn!(
                error = %crate::error::ErrorChain::new(&error),
                "a stored write is answered without its representation, which could not be read"
            );
            Value::Null
        });
        Self::new(body, meta)
    }

    /// A bodyless response carrying resource metadata: the delete outcome,
    /// which returns the deleted `version_uid` in `ETag` and `Location`
    /// (`204_COMPOSITION_deleted.yaml`).
    #[must_use]
    pub fn deleted(meta: ResourceMeta) -> Self {
        Self {
            body: Value::Null,
            meta: Some(meta),
        }
    }

    /// Whether the body is absent (a logically deleted read → `204`, or a
    /// bodyless delete outcome).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.body.is_null()
    }
}

/// A stored `CONTRIBUTION` as a caller reads it: the body, and whether it
/// leaves out what the caller may not read ([`ResourceMeta::redacted`]).
#[derive(Debug, Clone)]
pub struct ContributionRead {
    /// The `CONTRIBUTION`.
    pub body: Value,
    /// Whether a resolved `EHR_ACCESS` version in it is served without its
    /// marking and its signature.
    pub redacted: bool,
    /// The content identities of the versions it committed, each logical
    /// delete read through to the version it deleted, which its access record
    /// is classified by; empty when auditing is off.
    pub content: Vec<crate::system_log::categories::ContentIds>,
}

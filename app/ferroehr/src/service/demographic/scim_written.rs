// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a stored write of a SCIM User or Group is answered from.
//!
//! The representation is read after the commit, so a read that fails there
//! says nothing of the write. A client told of an error would send the write
//! again and get a `409` or a `412` for what it stored itself. No openEHR spec
//! governs SCIM: our own design over RFC 7644 §3.3 and §3.5, whose success
//! codes say that the write is done.

use crate::error::{ErrorChain, ServiceError};
use crate::ids::VoId;

/// A stored write of a User or a Group.
#[derive(Debug, Clone)]
pub enum ScimWritten<T> {
    /// The resource as it stands after the write.
    Resource(Box<T>),
    /// The write is stored and its resource cannot be read back.
    Unread {
        /// The `PERSON` or `GROUP` written.
        party: VoId,
        /// Its version, when the commit alone tells it: that of a Group counts
        /// its membership changes too.
        version_uid: Option<String>,
    },
}

impl<T> ScimWritten<T> {
    /// The answer to the stored write of `party`, whose version is
    /// `version_uid`: the resource `read` finds.
    ///
    /// It is no `Result`, so nothing that fails after the commit turns the
    /// write into an error.
    pub(super) async fn of(
        party: VoId,
        version_uid: Option<String>,
        read: impl Future<Output = Result<Option<T>, ServiceError>>,
    ) -> Self {
        match read.await {
            Ok(Some(resource)) => return Self::Resource(Box::new(resource)),
            Ok(None) => tracing::warn!(
                %party,
                "a stored SCIM write is answered without its resource, which is no longer found"
            ),
            Err(error) => tracing::warn!(
                %party,
                error = %ErrorChain::new(&error),
                "a stored SCIM write is answered without its resource, which could not be read"
            ),
        }
        Self::Unread { party, version_uid }
    }

    /// The resource, when it was read back.
    #[must_use]
    pub fn resource(self) -> Option<T> {
        match self {
            Self::Resource(resource) => Some(*resource),
            Self::Unread { .. } => None,
        }
    }
}

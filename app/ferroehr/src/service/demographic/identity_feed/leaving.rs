// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A document that goes to another record: what its copy is written from, and what keeps it
//! where it is. No openEHR spec governs it: our own design.

use uuid::Uuid;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::origins::DirectOrigin;
use crate::service::FerroEhrService;
use crate::storage::version_repo::read::VersionAt;
use crate::versioning::body::Body;
use crate::versioning::change::{Change, WriteEnvelope};
use crate::versioning::object_version_id::{TreeId, object_version_id};
use crate::versioning::origins::of_stored;
use crate::versioning::{Kind, SigningCtx};

/// The latest version of a document, ready to be written as the first one of its copy.
pub(super) struct Leaving<'a> {
    /// The version's id.
    pub(super) version: String,
    /// Its place in the version tree, which its deletion follows.
    pub(super) tree: TreeId,
    /// The copy: everything the version holds but its uid.
    pub(super) create: Change,
    /// How both writes are signed, with the system the data came from.
    pub(super) signing: SigningCtx<'a>,
}

impl FerroEhrService {
    /// The document `object` of `from` as it leaves that record.
    ///
    /// # Errors
    /// [`ServiceError::Conflict`] when it does not stand there any more, and
    /// [`ServiceError`] when a store does not answer.
    pub(super) async fn leaving(
        &self,
        from: EhrId,
        object: VoId,
    ) -> Result<Leaving<'_>, ServiceError> {
        let read = crate::versioning::read::read(
            &self.pool,
            self.spec_profile,
            VersionAt::Current(object),
        )
        .await?
        .filter(|read| read.ehr_id == Some(from))
        .ok_or_else(|| gone(object.0))?;
        let version = object_version_id(object, &read.creating_system_id, read.tree);
        let mut held = read.canonical;
        held.as_object_mut()
            .ok_or_else(|| gone(object.0))?
            .remove("uid");
        self.externalize_stored(Kind::Composition, &mut held)
            .await?;
        let origins = of_stored(read.origins.as_ref(), &held, &read.creating_system_id);
        let body = Body::Canonical(held);
        let template = body.template_id().map(str::to_owned);
        let envelope = WriteEnvelope {
            lifecycle_state: Some(read.lifecycle_state),
            lifecycle_text: read.lifecycle_state_text,
            ..WriteEnvelope::default()
        };
        let mut signing = self.signing_ctx();
        if let [origin] = origins.as_slice() {
            signing.direct_origin = DirectOrigin::One(origin.clone());
        }
        Ok(Leaving {
            version,
            tree: read.tree,
            create: Change::create(Kind::Composition, body, template, envelope),
            signing,
        })
    }
}

/// The refusal of a move of `document`, which is not there any more.
pub(super) fn gone(document: Uuid) -> ServiceError {
    ServiceError::conflict(format!("{document} was moved or deleted meanwhile"))
}

/// The refusal of a move of `document`, which is restricted itself.
pub(super) fn restricted_itself(document: Uuid) -> ServiceError {
    ServiceError::conflict(format!(
        "{document} has a restriction of its own, which the copy would not have: lift it first, \
         and set it again where the document goes"
    ))
}

/// The refusal of a move of `document`, which a professional holds back from the patient.
pub(super) fn held_back(document: Uuid) -> ServiceError {
    ServiceError::conflict(format!(
        "a professional holds {document} back from the patient's own access until it is \
         explained, and the copy would be open to the patient: move it once the hold has ended \
         or is released"
    ))
}

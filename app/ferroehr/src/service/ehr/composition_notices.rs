// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a COMPOSITION commit accepts without anyone checking it: how it joins
//! the write, and how it is read back. No openEHR spec governs notices: our own
//! design (#8189).

use openehr_base::prelude::ObjectVersionId;

use crate::error::ServiceError;
use crate::ids::{EhrId, VoId};
use crate::service::FerroEhrService;
use crate::service::response::ResourceMeta;
use crate::versioning::Kind;
use crate::versioning::body::Body;
use crate::versioning::change::WriteEnvelope;
use crate::versioning::notice::Notice;
use crate::versioning::object_version_id::{VersionIdError, components};

impl FerroEhrService {
    /// Accepts the body of a direct COMPOSITION write into `ehr_id`
    /// ([`Self::accept_body`]), a new version of `held` when it is
    /// one, and the episode it is placed in, and puts what nobody could check into
    /// its `envelope`.
    ///
    /// # Errors
    /// As [`Self::accept_body`], with the refusal of the placement among the
    /// inner ones.
    pub(super) async fn accept_placed(
        &self,
        (ehr_id, held): (EhrId, Option<VoId>),
        composition: &mut Body,
        envelope: &mut WriteEnvelope,
        incomplete: bool,
    ) -> Result<Result<(), ServiceError>, ServiceError> {
        let accepted = self
            .accept_body(
                Kind::Composition,
                (Some(ehr_id), held),
                composition,
                incomplete,
            )
            .await?;
        Ok(match accepted {
            Ok(notices) => {
                envelope.notices = notices;
                self.placement_declared(ehr_id, composition).await
            }
            Err(refused) => Err(refused),
        })
    }

    /// What the commit of the version `a_version_uid` accepted without anyone
    /// checking it, with the version's metadata.
    ///
    /// The version is read first, as [`Self::composition_at_version`] reads
    /// it, so one that does not exist here answers as it does there.
    ///
    /// # Errors
    /// As [`Self::composition_at_version`].
    pub async fn composition_notices(
        &self,
        ehr_id: EhrId,
        a_version_uid: ObjectVersionId,
    ) -> Result<(Vec<Notice>, Option<ResourceMeta>), ServiceError> {
        let (vo_id, version) = components(&a_version_uid).map_err(VersionIdError::into_argument)?;
        let system = a_version_uid.creating_system_id_str().to_owned();
        let read = self.composition_at_version(ehr_id, a_version_uid).await?;
        let notices = crate::storage::version_notice::of_version(
            &self.pool,
            vo_id,
            version.columns(),
            &system,
        )
        .await?;
        Ok((notices, read.meta))
    }
}

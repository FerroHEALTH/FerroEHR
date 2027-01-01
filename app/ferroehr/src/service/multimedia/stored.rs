// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The images of a stored version whose content another object takes over (#8847). No
//! openEHR spec governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): multimedia offload over stored fragments \
              (family 8): the body is the canonical JSON the commit stores"
)]

use serde_json::Value;

use crate::error::ServiceError;
use crate::service::FerroEhrService;
use crate::versioning::Kind;

#[cfg(feature = "multimedia")]
use super::{Images, refused};

impl FerroEhrService {
    /// Externalizes the large images the content `body` of a stored version holds inline,
    /// which it does when it was written before the object store was switched on. The
    /// images it names already are not judged: the server copies what stands.
    ///
    /// # Errors
    /// As [`FerroEhrService::externalize`].
    #[cfg(feature = "multimedia")]
    pub(crate) async fn externalize_stored(
        &self,
        kind: Kind,
        body: &mut Value,
    ) -> Result<(), ServiceError> {
        let Some(engine) = &self.multimedia else {
            return Ok(());
        };
        if engine.survey(body).map_err(refused)?.inline {
            self.offload(engine, kind, body, &mut Images::of(None))
                .await?;
        }
        Ok(())
    }

    /// The slim twin: externalization is compiled out.
    ///
    /// # Errors
    /// Infallible in this configuration.
    #[cfg(not(feature = "multimedia"))]
    #[expect(
        clippy::unused_async,
        clippy::unused_async_trait_impl,
        reason = "signature parity with the multimedia twin, which awaits"
    )]
    pub(crate) async fn externalize_stored(
        &self,
        _kind: Kind,
        _body: &mut Value,
    ) -> Result<(), ServiceError> {
        Ok(())
    }
}

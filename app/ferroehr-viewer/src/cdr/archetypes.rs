// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The archetypes the CDR stores, by ADL release.
//!
//! `GET {api}definition/archetype/adl1.4` and `…/adl2` answer the stored
//! archetype ids, ascending. Both are the CDR's own extension: the released
//! Definition API puts no archetype on the wire.

use http::Method;
use openehr_its::rest::client::Request;

use crate::cdr::dashboard::Adl;
use crate::cdr::{Cdr, CdrError, Credential};

impl Cdr {
    /// Lists the ids of the archetypes of `adl` the CDR stores.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn archetype_ids(
        &self,
        credential: &Credential,
        adl: Adl,
    ) -> Result<Vec<String>, CdrError> {
        self.send(
            Request::new(
                Method::GET,
                format!("/definition/archetype/{}", adl.segment()),
            ),
            credential,
        )
        .await
    }
}

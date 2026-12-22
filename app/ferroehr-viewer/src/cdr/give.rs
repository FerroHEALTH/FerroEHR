// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Giving a role of the access policy to another party.
//!
//! A gift is a new `ROLE` the other party performs, holding the role's own
//! capabilities and so its grants, created through the Demographic API's
//! `POST {api}demographic/role` (ITS-REST 1.1.0 Demographic API) with the
//! reason as its `AUDIT_DETAILS` description. RM `ROLE.performer` names the
//! actor and `ROLE.time_validity` the days the role holds. No openEHR
//! specification governs the access policy: FerroEHR's own design over its
//! draft access control package.

use http::{Method, StatusCode};
use jiff::civil::Date;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::{ClientError, Request};
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
use openehr_rm::v1_2::demographic::party::Party;
use uuid::Uuid;

use crate::cdr::parties::PartyKind;
use crate::cdr::status::AUDIT_DETAILS;
use crate::cdr::{Cdr, CdrError, Credential};

/// The openEHR terminology's "creation" change type, the first version of
/// an object.
pub const CREATION: &str = "249";

/// A role given to a party for a span of days.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Gift<'a> {
    /// The role whose grants are given.
    pub role: Uuid,
    /// The party that performs the new role.
    pub to: Uuid,
    /// Its kind, an actor's.
    pub kind: PartyKind,
    /// The first day the role holds.
    pub from: Date,
    /// The last day it holds, open when `None`.
    pub until: Option<Date>,
    /// The `openehr-audit-details` value the creation carries.
    pub audit: &'a str,
}

impl std::fmt::Debug for Gift<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gift")
            .field("role", &self.role)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The `ROLE` that gives `source`'s capabilities to the actor `gift` names:
/// the source without its version id, with the new performer and days.
///
/// # Errors
/// Returns [`CdrError::Shape`] when `source` is no role.
pub fn given(source: &Party, gift: &Gift<'_>) -> Result<Party, CdrError> {
    let Party::Role(role) = source else {
        return Err(CdrError::Shape);
    };
    let day = |date: Date| DvDate {
        normal_status: None,
        normal_range: None,
        other_reference_ranges: None,
        magnitude_status: None,
        accuracy: None,
        value: date.to_string(),
    };
    let mut role = role.clone();
    role.uid = None;
    role.performer = PartyRef {
        namespace: String::from("demographic"),
        r#type: String::from(gift.kind.class()),
        id: ObjectId::HierObjectId(HierObjectId::from(gift.to)),
    };
    role.time_validity = Some(Box::new(DvInterval {
        lower: Some(day(gift.from)),
        upper: gift.until.map(day),
        lower_unbounded: false,
        upper_unbounded: gift.until.is_none(),
        lower_included: true,
        upper_included: gift.until.is_some(),
    }));
    Ok(Party::Role(role))
}

impl Cdr {
    /// Gives the role `gift` names to its party: reads the role's latest
    /// version and creates the new `ROLE` [`given`] builds.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200` to the read and
    /// `201` to the creation, [`CdrError::Shape`] when the role is no role,
    /// and the errors of the calls.
    pub async fn give_role(
        &self,
        credential: &Credential,
        gift: &Gift<'_>,
    ) -> Result<(), CdrError> {
        let source = self.party(credential, PartyKind::Role, gift.role).await?;
        let role = given(&source, gift)?;
        let mut request = Request::new(Method::POST, String::from("/demographic/role"));
        request
            .header("Prefer", "return=minimal")
            .and_then(|()| request.header(AUDIT_DETAILS, gift.audit))
            .and_then(|()| request.json_body(&role, None))
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(&self.api, request, credential, StatusCode::CREATED)
            .await
            .map(drop)
    }
}

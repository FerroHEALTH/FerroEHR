// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A record's legal marks, the registers the CDR keeps beside its content.
//!
//! They are the restriction of processing (GDPR Art. 18), the objection to research
//! processing (GDPR Art. 21(6)), the access delay (EHDS Art. 3(3)) and the
//! retention anchor with the objects held from disposal.
//!
//! Every route is FerroEHR's own admin extension below `extensions/v1`
//! (`/admin/restriction`, `/admin/research-objection`, `/admin/access-delay`
//! and `/admin/retention/...`); no ITS-REST operation governs them.

use std::fmt;

use http::{Method, StatusCode};
use openehr_its::rest::client::{ClientError, Request};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// One row of the restriction register: a request, lifted or in force.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Restriction {
    /// The restricted versioned object, or `None` for the whole EHR.
    pub vo_id: Option<Uuid>,
    /// The GDPR Art. 18(1) point, `gdpr-18-1-a` to `-d`, or `national`.
    pub ground: String,
    /// When the restriction was requested, an RFC 3339 instant.
    pub requested_at: String,
    /// When it was lifted, if it was.
    pub lifted_at: Option<String>,
    /// The note recorded with it.
    pub note: Option<String>,
}

impl fmt::Debug for Restriction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Restriction")
            .field("ground", &self.ground)
            .finish_non_exhaustive()
    }
}

/// The restriction register, newest request first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Restrictions {
    /// Its rows.
    pub restrictions: Vec<Restriction>,
}

/// The objection to research processing.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Objection {
    /// Whether an objection stands with no override.
    pub objected: bool,
    /// When the person objected.
    pub objected_at: Option<String>,
    /// The controller's Art. 21(6) public-interest override ground.
    pub ground: Option<String>,
}

/// One hold of the access-delay register.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Delay {
    /// The held versioned object.
    pub vo_id: Uuid,
    /// `category` when the category map placed it, `professional` when a
    /// health professional did.
    pub basis: String,
    /// When the hold ends by itself.
    pub withheld_until: String,
    /// When a professional released it.
    pub released_at: Option<String>,
    /// The professional's note.
    pub note: Option<String>,
}

impl fmt::Debug for Delay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Delay")
            .field("basis", &self.basis)
            .finish_non_exhaustive()
    }
}

/// The access-delay register, newest hold first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Delays {
    /// Its rows.
    pub access_delays: Vec<Delay>,
}

/// The retention anchor of one EHR.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Anchor {
    /// The jurisdiction whose period applies.
    pub jurisdiction: String,
    /// The instant the period runs from.
    pub anchored_at: Option<String>,
    /// When an EHR-wide hold began.
    pub hold_at: Option<String>,
    /// The ground of the EHR-wide hold.
    pub hold_ground: Option<String>,
}

/// The anchor read: `None` while none is recorded.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Anchored {
    /// The anchor.
    pub anchor: Option<Anchor>,
}

/// One object held from disposal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DisposalHold {
    /// The held versioned object.
    pub vo_id: Uuid,
}

/// The objects held from disposal, newest hold first.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DisposalHolds {
    /// Its rows.
    pub holds: Vec<DisposalHold>,
}

/// A restriction of processing as the register takes it.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Restrict {
    /// The EHR.
    pub ehr_id: Uuid,
    /// The object it covers, or `None` for the whole EHR.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vo_id: Option<Uuid>,
    /// The ground.
    pub ground: String,
    /// The note, when one was written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl fmt::Debug for Restrict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Restrict")
            .field("ground", &self.ground)
            .finish_non_exhaustive()
    }
}

/// The retention facts of one EHR as the register takes them, all of them at
/// once: a part left out is cleared.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Anchoring {
    /// The EHR.
    pub ehr_id: Uuid,
    /// The jurisdiction whose period applies.
    pub jurisdiction: String,
    /// The instant the period runs from, once it is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchored_at: Option<String>,
    /// The hold of the whole record from disposal, when there is one.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub hold: Option<Holding>,
}

impl fmt::Debug for Anchoring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Anchoring")
            .field("jurisdiction", &self.jurisdiction)
            .field("hold", &self.hold.is_some())
            .finish_non_exhaustive()
    }
}

/// A hold of a whole record from disposal: its instant and its ground.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Holding {
    /// When it began.
    pub hold_at: jiff::Timestamp,
    /// Why the record is kept past its period.
    pub hold_ground: String,
}

impl fmt::Debug for Holding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Holding")
            .field("hold_at", &self.hold_at)
            .finish_non_exhaustive()
    }
}

/// The grain a lift or a release names: the EHR and, for one object, its
/// versioned object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Grain {
    /// The EHR.
    pub ehr_id: Uuid,
    /// The object, or `None` for the whole EHR.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vo_id: Option<Uuid>,
}

/// A hold of one composition from the person's own access, as the
/// access-delay register takes it.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Hold {
    /// The EHR that holds the composition.
    pub ehr_id: Uuid,
    /// The composition's versioned object.
    pub vo_id: Uuid,
    /// When the hold ends, or `None` for the CDR's limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<jiff::Timestamp>,
    /// Why the composition is held.
    pub note: String,
}

impl fmt::Debug for Hold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hold")
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

/// The objection the register records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Object {
    /// The EHR.
    pub ehr_id: Uuid,
    /// Whether the person objects.
    pub objected: bool,
}

/// A register of the legal marks, read for one EHR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Register {
    /// The restriction of processing register, as [`Restrictions`].
    Restriction,
    /// The objection to research processing, as [`Objection`].
    Objection,
    /// The access-delay register, as [`Delays`].
    AccessDelay,
    /// The retention anchor, as [`Anchored`].
    Anchor,
    /// The objects held from disposal, as [`DisposalHolds`].
    DisposalHolds,
}

/// A write of a legal mark, each answered with `204`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// Places a restriction, a [`Restrict`] body.
    Restrict,
    /// Lifts the restrictions in force at a [`Grain`].
    Lift,
    /// Records an [`Object`]ion.
    Object,
    /// Holds a composition from the person, a [`Hold`] body.
    Hold,
    /// Releases the held composition a [`Grain`] names.
    Release,
}

impl Register {
    /// The route below `{ext}admin/`.
    const fn route(self) -> &'static str {
        match self {
            Self::Restriction => "restriction",
            Self::Objection => "research-objection",
            Self::AccessDelay => "access-delay",
            Self::Anchor => "retention/anchor",
            Self::DisposalHolds => "retention/hold",
        }
    }
}

impl Write {
    /// The route below `{ext}admin/`.
    const fn route(self) -> &'static str {
        match self {
            Self::Restrict => "restriction",
            Self::Lift => "restriction/lift",
            Self::Object => "research-objection",
            Self::Hold => "access-delay",
            Self::Release => "access-delay/release",
        }
    }
}

impl Cdr {
    /// Reads `register` of `ehr_id` (`GET {ext}admin/{route}?ehr_id=`), FerroEHR's
    /// own extension, as `T`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, the `405` of a CDR
    /// whose admin API is off among them, and the errors of the call.
    pub async fn legal_register<T: serde::de::DeserializeOwned>(
        &self,
        credential: &Credential,
        register: Register,
        ehr_id: Uuid,
    ) -> Result<T, CdrError> {
        let mut request = Request::new(Method::GET, format!("/admin/{}", register.route()));
        request.query("ehr_id", ehr_id);
        decode(
            &self
                .answer(&self.extensions, request, credential, StatusCode::OK)
                .await?,
        )
    }

    /// Posts `body` as `write` (`POST {ext}admin/{route}`), FerroEHR's own
    /// extension, which answers `204`.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `404` of an object the EHR does not hold and the `400` of a CDR whose
    /// access delay is off or an end past its limit, and the errors of the
    /// call.
    pub async fn mark<B: Serialize + Sync>(
        &self,
        credential: &Credential,
        write: Write,
        body: &B,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::POST, format!("/admin/{}", write.route()));
        request
            .json_body(body, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }
}

impl Cdr {
    /// Records `anchoring` as the retention facts of its EHR
    /// (`PUT {extensions}admin/retention/anchor`), FerroEHR's own extension, which
    /// replaces the facts it held.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `204`, among them the
    /// `403` of a user outside the admin class and the `405` of a CDR whose
    /// admin API is off, and the errors of the call.
    pub async fn anchor(
        &self,
        credential: &Credential,
        anchoring: &Anchoring,
    ) -> Result<(), CdrError> {
        let mut request = Request::new(Method::PUT, format!("/admin/{}", Register::Anchor.route()));
        request
            .json_body(anchoring, None)
            .map_err(|source: ClientError| CdrError::Call { source })?;
        self.answer(
            &self.extensions,
            request,
            credential,
            StatusCode::NO_CONTENT,
        )
        .await
        .map(drop)
    }
}

/// The record's compositions, newest first, each by its version id, name and
/// start: what a mark covers is named from them, and the dialogs pick one.
pub const COMPOSITIONS: &str = "SELECT c/uid/value, c/name/value, c/context/start_time/value \
     FROM EHR e CONTAINS COMPOSITION c WHERE e/ehr_id/value = $ehr_id \
     ORDER BY c/context/start_time/value DESC LIMIT 200";

/// One composition of the record, as a mark names it.
#[derive(Clone, PartialEq, Eq)]
pub struct Named {
    /// The versioned object.
    pub vo_id: Uuid,
    /// The current version's id.
    pub uid: String,
    /// The composition's name.
    pub name: String,
    /// The start of its context, when it has one.
    pub start: Option<String>,
}

impl fmt::Debug for Named {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Named")
            .field("vo_id", &self.vo_id)
            .finish_non_exhaustive()
    }
}

impl Cdr {
    /// The record's compositions, newest first ([`COMPOSITIONS`]).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for a refused query and
    /// [`CdrError::Shape`] for a result set of another shape.
    pub async fn named_compositions(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Vec<Named>, CdrError> {
        let none = std::collections::BTreeMap::<&str, String>::new();
        let set = self
            .query(credential, Scope::Record(ehr_id), COMPOSITIONS, &none)
            .await?;
        set.rows
            .into_iter()
            .map(|row| match row.as_slice() {
                [uid, name, start] => {
                    let uid = uid.as_str().ok_or(CdrError::Shape)?;
                    let vo_id = uid
                        .split("::")
                        .next()
                        .and_then(|object| object.parse().ok())
                        .ok_or(CdrError::Shape)?;
                    Ok(Named {
                        vo_id,
                        uid: uid.to_owned(),
                        name: name.as_str().ok_or(CdrError::Shape)?.to_owned(),
                        start: start.as_str().map(str::to_owned),
                    })
                }
                _ => Err(CdrError::Shape),
            })
            .collect()
    }
}

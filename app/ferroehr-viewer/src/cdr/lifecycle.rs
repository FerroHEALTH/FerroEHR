// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lifecycle state of a version, and the states the next one may have.
//!
//! RM 1.2.0 common, "Version Lifecycle": `ORIGINAL_VERSION.lifecycle_state`
//! follows a state machine, and each transition is a new version. A write
//! names the state of the version it makes, since the CDR sets `complete`
//! where a client names none (ITS-REST 1.1.0 overview, "openehr-version and
//! openehr-audit-details").

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use openehr_its::json::from_canonical_value;
use openehr_its::rest::client::{Request, path_segment};
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_rm::v1_2::demographic::party::Party;
use openehr_rm::v1_2::ehr::ehr_access::EhrAccess;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;
use openehr_term::codes::VersionLifecycleState;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::cdr::composition::VersionUid;
use crate::cdr::query::Scope;
use crate::cdr::{Cdr, CdrError, Credential, decode};

/// The header that carries a write's `VERSION.lifecycle_state` (ITS-REST
/// 1.1.0 overview, "openehr-version and openehr-audit-details").
pub const VERSION: &str = "openehr-version";

/// The `openehr-version` value of a write of a version in `state`.
#[must_use]
pub fn version_header(state: VersionLifecycleState) -> String {
    format!("lifecycle_state.code_string=\"{}\"", state.code())
}

/// The state `coded` names, `None` for a code of no lifecycle state.
fn named(coded: &DvCodedText) -> Option<VersionLifecycleState> {
    VersionLifecycleState::from_code(&coded.defining_code.code_string)
}

/// A version whose author has not finished it (RM 1.2.0 common, "Version
/// Lifecycle"): what it holds may be partial and unreviewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Draft {
    /// It is being written, `553|incomplete|`.
    Incomplete,
    /// It was given up, `801|abandoned|`.
    Abandoned,
}

impl Draft {
    /// Whether the version whose state has the code `code` is a draft, `None` for
    /// one that is not.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for no code and for one of no lifecycle state: a
    /// version that could be a draft is never told as a finished one.
    pub fn of(code: Option<&str>) -> Result<Option<Self>, CdrError> {
        match code.and_then(VersionLifecycleState::from_code) {
            Some(VersionLifecycleState::Incomplete) => Ok(Some(Self::Incomplete)),
            Some(VersionLifecycleState::Abandoned) => Ok(Some(Self::Abandoned)),
            Some(_) => Ok(None),
            None => Err(CdrError::Shape),
        }
    }
}

/// The state of `version`, `None` for a code of no lifecycle state.
#[must_use]
pub fn state_of<T>(version: &OriginalVersion<T>) -> Option<VersionLifecycleState> {
    named(&version.lifecycle_state)
}

/// The states a version with content may have after one in `state`, the state
/// itself first where a version may stay in it.
///
/// A deletion is no write of content, and a deleted version has none to edit.
#[must_use]
pub fn states_after(state: VersionLifecycleState) -> &'static [VersionLifecycleState] {
    use VersionLifecycleState::{Abandoned, Complete, Deleted, Inactive, Incomplete};
    match state {
        Complete => &[Complete, Incomplete, Inactive],
        Incomplete => &[Incomplete, Complete, Abandoned],
        Inactive => &[Complete, Incomplete],
        Abandoned => &[Incomplete],
        Deleted => &[],
    }
}

/// The state of the code `chosen`, when a version after one in `state` may
/// have it.
#[must_use]
pub fn next_state(
    state: Option<VersionLifecycleState>,
    chosen: &str,
) -> Option<VersionLifecycleState> {
    states_after(state?)
        .iter()
        .copied()
        .find(|state| state.code() == chosen.trim())
}

/// The state of the version after one in `state`: the one of the code
/// `chosen`, and without a choice the state itself, where a version may stay
/// in it.
#[must_use]
pub fn chosen_or_kept(
    state: Option<VersionLifecycleState>,
    chosen: Option<&str>,
) -> Option<VersionLifecycleState> {
    match chosen.map(str::trim).filter(|code| !code.is_empty()) {
        Some(code) => next_state(state, code),
        None => next_state(state, state?.code()),
    }
}

/// What one version holds.
pub struct Stored<T> {
    /// Its content, `None` for a deleted version.
    pub content: Option<T>,
    /// Its state, `None` for a code of no lifecycle state.
    pub state: Option<VersionLifecycleState>,
}

impl<T> std::fmt::Debug for Stored<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stored")
            .field("content", &self.content.is_some())
            .field("state", &self.state)
            .finish()
    }
}

/// A `VERSION`, as far as its content and its lifecycle state.
// NOTE: RM 1.2.0 common, IMPORTED_VERSION: its data and lifecycle state are those of the
// ORIGINAL_VERSION in its item.
#[derive(Deserialize)]
struct Enveloped<T> {
    /// The state of an `ORIGINAL_VERSION`.
    lifecycle_state: Option<DvCodedText>,
    /// The content of an `ORIGINAL_VERSION`.
    data: Option<T>,
    /// The version an `IMPORTED_VERSION` wraps.
    item: Option<Box<Enveloped<T>>>,
}

impl<T> Enveloped<T> {
    /// What the version holds.
    ///
    /// # Errors
    /// Returns [`CdrError::Shape`] for one that is neither class of version.
    fn stored(self) -> Result<Stored<T>, CdrError> {
        match (self.lifecycle_state, self.item) {
            (Some(state), None) => Ok(Stored {
                content: self.data,
                state: named(&state),
            }),
            (None, Some(original)) => original.stored(),
            _ => Err(CdrError::Shape),
        }
    }
}

/// The path of the version `uid` of a party.
fn party_version(uid: &VersionUid) -> String {
    format!(
        "/demographic/versioned_party/{}/version/{}",
        uid.object(),
        path_segment(uid)
    )
}

/// The path of the version `uid` of the `EHR_STATUS` of the EHR `ehr_id`.
fn ehr_status_version(ehr_id: Uuid, uid: &VersionUid) -> String {
    format!(
        "/ehr/{ehr_id}/versioned_ehr_status/version/{}",
        path_segment(uid)
    )
}

/// The state of the current version of a record's directory: each of
/// its folders is in the one version, so one row says it.
///
/// NOTE: ITS-REST 1.1.0 has no operation that answers the version of a directory; AQL 1.1,
/// "Version predicate": `VERSION v` is the latest version.
pub const DIRECTORY_STATE: &str = "SELECT v/uid/value, v/lifecycle_state/defining_code/code_string \
     FROM EHR e CONTAINS VERSION v CONTAINS FOLDER f WHERE e/ehr_id/value = $ehr_id LIMIT 1";

/// [`DIRECTORY_STATE`] of the version `$version` of the directory, the
/// latest or an earlier one.
pub const DIRECTORY_VERSION_STATE: &str = "SELECT v/uid/value, v/lifecycle_state/defining_code/code_string \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS FOLDER f \
     WHERE e/ehr_id/value = $ehr_id AND v/uid/value = $version LIMIT 1";

/// The version `$version` of a record's `EHR_ACCESS` and its state.
pub const ACCESS_VERSION: &str = "SELECT v/uid/value, v/lifecycle_state/defining_code/code_string, a \
     FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS EHR_ACCESS a \
     WHERE e/ehr_id/value = $ehr_id AND v/uid/value = $version LIMIT 1";

impl Cdr {
    /// Reads what the version at `path` below `base` holds.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for one that is no version, and the errors of the
    /// call.
    pub(super) async fn stored_version<T: DeserializeOwned>(
        &self,
        credential: &Credential,
        base: &Url,
        path: String,
    ) -> Result<Stored<T>, CdrError> {
        let request = Request::new(Method::GET, path);
        let version: Enveloped<T> = decode(
            &self
                .answer(base, request, credential, StatusCode::OK)
                .await?,
        )?;
        version.stored()
    }

    /// Reads the version `uid` of a party (`GET {api}
    /// demographic/versioned_party/{object}/version/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn party_version(
        &self,
        credential: &Credential,
        uid: &VersionUid,
    ) -> Result<Stored<Party>, CdrError> {
        self.stored_version(credential, &self.api, party_version(uid))
            .await
    }

    /// Reads the version `uid` of the `EHR_STATUS` of the EHR `ehr_id`
    /// (`GET {api}ehr/{ehr_id}/versioned_ehr_status/version/{uid}`).
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_status_version(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Stored<EhrStatus>, CdrError> {
        self.stored_version(credential, &self.api, ehr_status_version(ehr_id, uid))
            .await
    }

    /// Reads the state of the version `uid` of a party (`GET {api}
    /// demographic/versioned_party/{object}/version/{uid}`), `None` for a
    /// code of no lifecycle state.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn party_state(
        &self,
        credential: &Credential,
        uid: &VersionUid,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let version: Stored<IgnoredAny> = self
            .stored_version(credential, &self.api, party_version(uid))
            .await?;
        Ok(version.state)
    }

    /// Reads the state of the version `uid` of the `EHR_STATUS` of the EHR
    /// `ehr_id` (`GET {api}ehr/{ehr_id}/versioned_ehr_status/version/{uid}`),
    /// `None` for a code of no lifecycle state.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_status_state(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let version: Stored<IgnoredAny> = self
            .stored_version(credential, &self.api, ehr_status_version(ehr_id, uid))
            .await?;
        Ok(version.state)
    }

    /// Reads the version `uid` of the `EHR_ACCESS` of the EHR `ehr_id` and its
    /// state with [`ACCESS_VERSION`]. A version the query does not show the
    /// caller is read as the record's current settings, when it is the current
    /// one. That read names no state, so the version then counts as complete.
    /// Neither for any other version.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a row of another form, and the errors of the
    /// calls.
    pub async fn ehr_access_version(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Stored<EhrAccess>, CdrError> {
        let parameters = BTreeMap::from([("version", uid.to_string())]);
        let mut set = self
            .query(
                credential,
                Scope::Record(ehr_id),
                ACCESS_VERSION,
                &parameters,
            )
            .await?;
        let Some(row) = set.rows.pop() else {
            // NOTE: our own design (#8418), the CDR shows some settings to their person by the
            // read of the record alone, and they save and withdraw in them all the same.
            let current = self.ehr_access(credential, ehr_id).await?;
            let asked = uid.to_string();
            let is_asked = current.uid.as_ref().is_some_and(|uid| uid.value() == asked);
            return Ok(Stored {
                content: is_asked.then_some(current),
                state: is_asked.then_some(VersionLifecycleState::Complete),
            });
        };
        let [_, code, access] = row.as_slice() else {
            return Err(CdrError::Shape);
        };
        Ok(Stored {
            content: Some(from_canonical_value(access).map_err(|_unread| CdrError::Shape)?),
            state: code.as_str().and_then(VersionLifecycleState::from_code),
        })
    }

    /// Reads the version id and the state of the current version of the
    /// directory of the EHR `ehr_id` with [`DIRECTORY_STATE`], `None` for a
    /// record without one.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`,
    /// [`CdrError::Shape`] for a row of another form, and the errors of the
    /// call.
    pub async fn directory_state(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
    ) -> Result<Option<(String, VersionLifecycleState)>, CdrError> {
        self.state_row(credential, ehr_id, DIRECTORY_STATE, &BTreeMap::new())
            .await
    }

    /// Reads the state of the version `uid` of the record `ehr_id` with `aql`,
    /// [`DIRECTORY_VERSION_STATE`], `None` for no such version.
    ///
    /// # Errors
    /// Returns the errors of [`Self::directory_state`].
    pub async fn queried_state(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        aql: &str,
        uid: &VersionUid,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let uid = uid.to_string();
        let parameters = BTreeMap::from([("version", uid.clone())]);
        let row = self.state_row(credential, ehr_id, aql, &parameters).await?;
        Ok(row.filter(|(held, _)| *held == uid).map(|(_, state)| state))
    }

    /// The version id and the state in the one row `aql` answers, `None` for
    /// no row.
    async fn state_row(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        aql: &str,
        parameters: &BTreeMap<&str, String>,
    ) -> Result<Option<(String, VersionLifecycleState)>, CdrError> {
        let set = self
            .query(credential, Scope::Record(ehr_id), aql, parameters)
            .await?;
        let Some(row) = set.rows.first() else {
            return Ok(None);
        };
        let [uid, code] = row.as_slice() else {
            return Err(CdrError::Shape);
        };
        let state = code.as_str().and_then(VersionLifecycleState::from_code);
        match (uid.as_str(), state) {
            (Some(uid), Some(state)) => Ok(Some((uid.to_owned(), state))),
            _ => Err(CdrError::Shape),
        }
    }
}

#[cfg(test)]
mod tests {
    use openehr_term::codes::VersionLifecycleState::{
        self, Abandoned, Complete, Deleted, Inactive, Incomplete,
    };

    use openehr_query::parser::parse_str;

    use super::{
        ACCESS_VERSION, DIRECTORY_STATE, DIRECTORY_VERSION_STATE, Draft, Enveloped, chosen_or_kept,
        states_after, version_header,
    };

    #[test]
    fn every_state_query_parses() {
        for aql in [DIRECTORY_STATE, DIRECTORY_VERSION_STATE, ACCESS_VERSION] {
            assert!(parse_str(aql).is_ok(), "{aql}");
        }
    }

    /// RM 1.2.0 common, "Version Lifecycle"; the openEHR group `version lifecycle state`.
    #[test]
    fn a_draft_is_told_and_a_version_without_a_state_is_refused() {
        for (code, draft) in [
            ("532", None),
            ("553", Some(Draft::Incomplete)),
            ("800", None),
            ("801", Some(Draft::Abandoned)),
        ] {
            assert_eq!(Draft::of(Some(code)).expect("a state"), draft, "{code}");
        }
        for code in [None, Some("249"), Some("complete")] {
            assert!(Draft::of(code).is_err(), "{code:?}");
        }
    }

    /// RM 1.2.0 common, `IMPORTED_VERSION`: the content and the state are
    /// those of the version it wraps.
    #[test]
    fn an_imported_version_holds_what_its_original_holds() {
        let original = r#"{"_type": "ORIGINAL_VERSION", "data": 7, "lifecycle_state": {
            "_type": "DV_CODED_TEXT", "value": "incomplete", "defining_code": {
                "_type": "CODE_PHRASE", "code_string": "553",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}}}"#;
        let imported = format!(r#"{{"_type": "IMPORTED_VERSION", "item": {original}}}"#);
        for version in [original, imported.as_str()] {
            let version: Enveloped<u8> = serde_json::from_str(version).expect("a version");
            let stored = version.stored().expect("what it holds");
            assert_eq!((stored.content, stored.state), (Some(7), Some(Incomplete)));
        }
    }

    #[test]
    fn what_is_no_version_holds_nothing() {
        let version: Enveloped<u8> = serde_json::from_str(r#"{"data": 7}"#).expect("an object");
        assert!(version.stored().is_err(), "it names no state");
    }

    #[test]
    fn a_draft_and_a_finished_version_may_stay_what_they_are() {
        for state in [Complete, Incomplete] {
            assert_eq!(states_after(state).first(), Some(&state));
        }
    }

    #[test]
    fn an_inactive_and_an_abandoned_version_only_come_back_into_use() {
        assert_eq!(states_after(Inactive), [Complete, Incomplete]);
        assert_eq!(states_after(Abandoned), [Incomplete]);
    }

    #[test]
    fn a_version_keeps_its_state_unless_another_is_chosen() {
        assert_eq!(chosen_or_kept(Some(Incomplete), None), Some(Incomplete));
        assert_eq!(
            chosen_or_kept(Some(Incomplete), Some(" ")),
            Some(Incomplete)
        );
        assert_eq!(
            chosen_or_kept(Some(Incomplete), Some("532")),
            Some(Complete)
        );
        assert_eq!(chosen_or_kept(Some(Inactive), None), None);
        assert_eq!(chosen_or_kept(Some(Abandoned), Some("532")), None);
        assert_eq!(chosen_or_kept(None, Some("532")), None);
    }

    #[test]
    fn a_deleted_version_has_no_next_one_to_edit() {
        let none: &[VersionLifecycleState] = &[];
        assert_eq!(states_after(Deleted), none);
    }

    #[test]
    fn a_state_travels_by_its_code() {
        assert_eq!(
            version_header(Incomplete),
            "lifecycle_state.code_string=\"553\""
        );
    }
}

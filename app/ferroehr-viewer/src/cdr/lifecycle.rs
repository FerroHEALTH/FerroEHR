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
use openehr_its::rest::client::{Request, path_segment};
use openehr_rm::v1_2::common::change_control::original_version::OriginalVersion;
use openehr_rm::v1_2::data_types::text::dv_coded_text::DvCodedText;
use openehr_term::codes::VersionLifecycleState;
use serde::Deserialize;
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

/// An `ORIGINAL_VERSION`, as far as its lifecycle state.
#[derive(Deserialize)]
struct Enveloped {
    /// Its state.
    lifecycle_state: DvCodedText,
}

/// The state of the current version of a record's directory: each of
/// its folders is in the one version, so one row says it.
///
/// NOTE: ITS-REST 1.1.0 has no operation that answers the version of a directory; AQL 1.1,
/// "Version predicate": `VERSION v` is the latest version.
pub const DIRECTORY_STATE: &str = "SELECT v/uid/value, v/lifecycle_state/defining_code/code_string \
     FROM EHR e CONTAINS VERSION v CONTAINS FOLDER f WHERE e/ehr_id/value = $ehr_id LIMIT 1";

impl Cdr {
    /// Reads the state of the version at `path` below `base`, an
    /// `ORIGINAL_VERSION`.
    async fn version_state(
        &self,
        credential: &Credential,
        base: &Url,
        path: String,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let request = Request::new(Method::GET, path);
        let version: Enveloped = decode(
            &self
                .answer(base, request, credential, StatusCode::OK)
                .await?,
        )?;
        Ok(named(&version.lifecycle_state))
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
        let path = format!(
            "/demographic/versioned_party/{}/version/{}",
            uid.object(),
            path_segment(uid)
        );
        self.version_state(credential, &self.api, path).await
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
        let path = format!(
            "/ehr/{ehr_id}/versioned_ehr_status/version/{}",
            path_segment(uid)
        );
        self.version_state(credential, &self.api, path).await
    }

    /// Reads the state of the version `uid` of the `EHR_ACCESS` of the EHR
    /// `ehr_id` (`GET {extensions}ehr/{ehr_id}/versioned_ehr_access/version/
    /// {uid}`), `None` for a code of no lifecycle state.
    ///
    /// # Errors
    /// Returns [`CdrError::Status`] for any answer but `200`, and the errors
    /// of the call.
    pub async fn ehr_access_state(
        &self,
        credential: &Credential,
        ehr_id: Uuid,
        uid: &VersionUid,
    ) -> Result<Option<VersionLifecycleState>, CdrError> {
        let path = format!(
            "/ehr/{ehr_id}/versioned_ehr_access/version/{}",
            path_segment(uid)
        );
        self.version_state(credential, &self.extensions, path).await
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
        let set = self
            .query(
                credential,
                Scope::Record(ehr_id),
                DIRECTORY_STATE,
                &BTreeMap::<&str, String>::new(),
            )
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

    use super::{chosen_or_kept, states_after, version_header};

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

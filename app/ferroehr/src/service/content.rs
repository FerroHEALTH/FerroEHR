// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The content of a direct write as its door read it: typed RM, or the
//! canonical value of a draft that lacks a mandatory value.
//!
//! RM common master06 §Incomplete Content: in the `incomplete` state
//! "mandatory attributes may be absent", which typed RM cannot hold. ITS-REST
//! overview `Requests_and_responses.md` §"openehr-version and
//! openehr-audit-details": `PUT` and `POST` on a resource "MUST internally be
//! executed using the 'native' way", so such a draft is judged and stored as a
//! CONTRIBUTION's is.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694): the canonical value of an incomplete version, \
              which has no typed form"
)]

use openehr_base::prelude::UidBasedId;
use openehr_rm::prelude::Composition;
use openehr_rm::v1_2::validate::incomplete::name_classes;
use serde_json::Value;

use crate::error::ServiceError;
use crate::service::version_update::WriteRequest;
use crate::versioning::Kind;
use crate::versioning::body::{Body, decoded};

/// The content of a direct write of a `T`.
pub enum Content<T> {
    /// The document, read strictly.
    Read(T),
    /// The canonical value of a draft the strict reader refuses. A write in a
    /// lifecycle state that demands every value is refused for it.
    Lacking(Value),
    /// The canonical value of a document that only the released RM generation
    /// defines, read strictly by its classes under the `stable` profile.
    Released(Value),
}

/// Names the form alone: the content is clinical.
impl<T> std::fmt::Debug for Content<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Content::Read(_) => "Read(..)",
            Content::Lacking(_) => "Lacking(..)",
            Content::Released(_) => "Released(..)",
        })
    }
}

impl<T> Content<T> {
    /// The same content, a document that was read as `f` makes it.
    #[must_use]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Content<U> {
        match self {
            Content::Read(rm) => Content::Read(f(rm)),
            Content::Lacking(value) => Content::Lacking(value),
            Content::Released(value) => Content::Released(value),
        }
    }
}

impl Content<Composition> {
    /// The template the COMPOSITION names.
    #[must_use]
    pub fn template_id(&self) -> Option<&str> {
        match self {
            Content::Read(rm) => rm
                .archetype_details
                .as_ref()
                .and_then(|details| details.template_id.as_ref())
                .map(|id| id.value.as_str()),
            Content::Lacking(value) | Content::Released(value) => value
                .pointer("/archetype_details/template_id/value")
                .and_then(Value::as_str),
        }
    }

    /// The `uid` the COMPOSITION states.
    #[must_use]
    pub fn uid(&self) -> Option<&str> {
        match self {
            Content::Read(rm) => rm.uid.as_ref().map(UidBasedId::value),
            Content::Lacking(value) | Content::Released(value) => {
                value.pointer("/uid/value").and_then(Value::as_str)
            }
        }
    }
}

impl<T> WriteRequest<Content<T>> {
    /// The request over the body of `kind` it commits.
    ///
    /// A demographic draft is always its canonical value, which its checks read
    /// for what is wrong and not for what is missing. An object that names no
    /// class is given its declared one, unless a signature covers the content.
    ///
    /// # Errors
    /// The strict reader's refusal of a value that lacks something in a
    /// lifecycle state that demands it.
    pub(in crate::service) fn into_body(
        self,
        kind: Kind,
    ) -> Result<WriteRequest<Body>, ServiceError>
    where
        Body: From<T>,
    {
        let (incomplete, signed) = (self.may_lack_values(), self.signature.is_some());
        self.try_map(|content| match content {
            Content::Read(rm) if incomplete && kind.is_demographic() => {
                Ok(Body::Canonical(Body::from(rm).into_canonical()))
            }
            Content::Read(rm) => Ok(Body::from(rm)),
            Content::Lacking(mut value) => {
                if !signed {
                    name_classes(&mut value, kind.as_str());
                }
                decoded(kind, value, incomplete)
            }
            Content::Released(value) => Ok(Body::Canonical(value)),
        })
    }
}

#[cfg(test)]
mod tests {
    use openehr_rm::prelude::Folder;
    use serde_json::json;

    use super::*;

    fn draft(state: Option<&str>) -> Result<WriteRequest<Body>, ServiceError> {
        let mut request = WriteRequest::new(Content::<Folder>::Lacking(json!({
            "archetype_node_id": "openEHR-EHR-FOLDER.generic.v1",
            "folders": [{ "archetype_node_id": "at0001" }]
        })));
        request.lifecycle_state = state.map(str::to_owned);
        request.into_body(Kind::Folder)
    }

    /// RM common master06 §Version Lifecycle: a version is `complete` unless it
    /// says otherwise, and a complete one lacks nothing.
    #[test]
    fn a_value_that_lacks_something_is_no_body_of_a_complete_version() {
        for state in [None, Some("532"), Some("800")] {
            assert!(draft(state).is_err(), "{state:?}");
        }
    }

    #[test]
    fn a_draft_names_the_class_of_every_object() {
        for state in ["553", "801"] {
            let request = draft(Some(state)).expect("a draft may lack its name");
            let body = request.data.canonical().expect("a canonical value");
            assert_eq!(body["_type"], "FOLDER");
            assert_eq!(body["folders"][0]["_type"], "FOLDER");
        }
    }

    #[test]
    fn the_debug_form_shows_no_content() {
        let content = Content::<Composition>::Lacking(json!({ "name": "Jane" }));
        assert_eq!(format!("{content:?}"), "Lacking(..)");
    }
}

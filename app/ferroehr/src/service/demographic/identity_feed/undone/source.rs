// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a stored document states of the system its data came from, as far as the
//! review of an undone merge reads it.

use serde::Deserialize;

use super::ReceivedFor;
use crate::privacy::masked;
use crate::versioning::committer::bound::CLIENT_TYPE;

/// A stored body, as far as a review reads it.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Stated {
    name: Option<Value>,
    archetype_details: Option<Details>,
    feeder_audit: Option<Feeder>,
}

/// The `ARCHETYPED` of a body.
#[derive(Deserialize)]
struct Details {
    template_id: Option<Value>,
}

#[derive(Deserialize)]
struct Feeder {
    originating_system_audit: Option<Source>,
}

/// A `FEEDER_AUDIT_DETAILS` (RM Common IM): the system and whom the data is of.
#[derive(Deserialize)]
pub(super) struct Source {
    pub(super) system_id: Option<String>,
    subject: Option<Proxy>,
}

/// A `PARTY_PROXY` by its reference or its first identifier.
#[derive(Deserialize)]
struct Proxy {
    external_ref: Option<Reference>,
    #[serde(default)]
    identifiers: Vec<Named>,
}

#[derive(Deserialize)]
struct Reference {
    id: Option<Value>,
    namespace: Option<String>,
}

#[derive(Deserialize)]
struct Value {
    value: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    id: Option<String>,
    issuer: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
}

impl Stated {
    /// What `body` states.
    pub(super) fn read(body: &str) -> Self {
        // NOTE: our own design, a stored body is canonical JSON the codec wrote; one that does not
        // read states nothing, which is what the review then says of it.
        serde_json::from_str(body).unwrap_or_default()
    }

    /// The name of the document.
    pub(super) fn name(&mut self) -> Option<String> {
        self.name.take()?.value
    }

    /// The template it was written with.
    pub(super) fn template_id(&mut self) -> Option<String> {
        self.archetype_details.take()?.template_id?.value
    }

    /// The system its data came from.
    pub(super) fn source(self) -> Option<Source> {
        self.feeder_audit?.originating_system_audit
    }
}

impl Source {
    /// Whom it names as the subject of the data, masked.
    pub(super) fn received_for(self) -> Option<ReceivedFor> {
        self.subject?.named()
    }
}

/// The name `committer`, the canonical `AUDIT_DETAILS.committer`, states.
pub(super) fn name(committer: &str) -> Option<String> {
    // NOTE: our own design, a stored committer is canonical JSON the codec wrote; one that states
    // no name reads as none.
    serde_json::from_str::<Committer>(committer).ok()?.name
}

/// The name of the client `committer`, the canonical `AUDIT_DETAILS.committer`,
/// states: a connected system that wrote for no person. `None` for anybody else.
pub(super) fn client(committer: &str) -> Option<String> {
    // NOTE: our own design, a stored committer is canonical JSON the codec wrote; one that names no
    // client reads as none.
    let committer = serde_json::from_str::<Committer>(committer).ok()?;
    let system = committer
        .identifiers
        .iter()
        .find(|identifier| identifier.kind.as_deref() == Some(CLIENT_TYPE))?;
    committer.name.or_else(|| system.id.clone())
}

/// A committer by its name and the types of its identifiers.
#[derive(Deserialize)]
struct Committer {
    name: Option<String>,
    #[serde(default)]
    identifiers: Vec<Named>,
}

impl Proxy {
    /// Whom it names, masked.
    fn named(self) -> Option<ReceivedFor> {
        let by_reference = self
            .external_ref
            .and_then(|reference| Some((reference.id?.value?, reference.namespace)));
        let (id, namespace) = by_reference.or_else(|| {
            self.identifiers
                .into_iter()
                .find_map(|named| Some((named.id?, named.issuer)))
        })?;
        Some(ReceivedFor {
            id: masked(&id),
            namespace,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(body: &str) -> Option<ReceivedFor> {
        Stated::read(body).source()?.received_for()
    }

    #[test]
    fn a_body_names_whom_its_data_was_received_for_masked() {
        let referenced = r#"{"_type":"COMPOSITION","feeder_audit":{"originating_system_audit":
            {"system_id":"lab-1","subject":{"_type":"PARTY_IDENTIFIED",
             "external_ref":{"namespace":"urn:oid:2.999.4","id":{"value":"NAT-000123"}}}}}}"#;
        assert_eq!(
            received(referenced),
            Some(ReceivedFor {
                id: "****0123".to_owned(),
                namespace: Some("urn:oid:2.999.4".to_owned()),
            })
        );
        let identified = r#"{"feeder_audit":{"originating_system_audit":{"system_id":"lab-1",
            "subject":{"identifiers":[{"id":"NAT-000456","issuer":"lab"}]}}}}"#;
        assert_eq!(
            received(identified).map(|named| named.id).as_deref(),
            Some("****0456")
        );
        assert_eq!(received(r#"{"_type":"COMPOSITION"}"#), None);
    }

    #[test]
    fn a_body_states_its_name_and_its_template() {
        let body = r#"{"name":{"_type":"DV_TEXT","value":"Laboratory result"},
            "archetype_details":{"template_id":{"value":"Laboratory result report"}}}"#;
        let mut stated = Stated::read(body);
        assert_eq!(stated.name().as_deref(), Some("Laboratory result"));
        assert_eq!(
            stated.template_id().as_deref(),
            Some("Laboratory result report")
        );
        assert!(stated.source().is_none(), "no feeder");
        let mut bare = Stated::read(r#"{"archetype_details":{}}"#);
        assert_eq!((bare.name(), bare.template_id()), (None, None));
    }

    #[test]
    fn a_committer_is_a_connected_system_by_the_type_of_its_identifier() {
        let system = r#"{"_type":"PARTY_IDENTIFIED","name":"lab-feed","identifiers":[
            {"id":"lab-feed","issuer":"https://as.example","type":"client"}]}"#;
        assert_eq!(client(system).as_deref(), Some("lab-feed"));
        let person = r#"{"_type":"PARTY_IDENTIFIED","name":"Dr. Jansen","identifiers":[
            {"id":"jansen","issuer":"https://as.example","type":"oauth2"}]}"#;
        assert_eq!(client(person), None);
        assert_eq!(client(r#"{"_type":"PARTY_SELF"}"#), None);
    }
}

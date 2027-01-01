// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who composed a document (RM 1.2.0 `COMPOSITION.composer`), as a list
//! says it.

use std::fmt;

use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use serde::Serialize;

use crate::views::record::about::About;

/// The composer of a document.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Writer {
    /// Whether it is the patient.
    pub patient: bool,
    /// The relationship to the patient, by its text.
    pub relationship: Option<String>,
    /// The name, when the document gives one.
    pub name: Option<String>,
    /// The class of the party the document refers to, when it gives no name.
    pub reference: Option<String>,
}

impl fmt::Debug for Writer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Writer").finish_non_exhaustive()
    }
}

/// The `PARTY_REF.type` of `composer`.
fn referred(composer: &PartyProxy) -> Option<String> {
    let reference = match composer {
        PartyProxy::PartySelf(_) => return None,
        PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(party)) => &party.external_ref,
        PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(party)) => &party.external_ref,
    };
    reference.as_ref().map(|reference| reference.r#type.clone())
}

impl From<&PartyProxy> for Writer {
    fn from(composer: &PartyProxy) -> Self {
        let other = About::other(composer);
        Self {
            patient: other.is_none(),
            relationship: other.as_ref().and_then(|other| other.relationship.clone()),
            reference: other
                .as_ref()
                .filter(|other| other.name.is_none())
                .and_then(|_| referred(composer)),
            name: other.and_then(|other| other.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::record::sample::{patient, related};

    #[test]
    fn a_document_of_the_patient_says_so() {
        let writer = Writer::from(&patient());
        assert!(writer.patient);
        assert_eq!((None, None), (writer.relationship, writer.name));
    }

    #[test]
    fn a_representative_keeps_the_relationship_and_the_name() {
        let writer = Writer::from(&related("10", "mother", Some("Robin Sample")));
        assert!(!writer.patient);
        assert_eq!(Some("mother"), writer.relationship.as_deref());
        assert_eq!(Some("Robin Sample"), writer.name.as_deref());
    }

    #[test]
    fn a_professional_has_a_name_alone() {
        let composer: PartyProxy = openehr_its::json::from_canonical_json(
            r#"{"_type":"PARTY_IDENTIFIED","name":"Sam Example"}"#,
        )
        .expect("a party");
        let writer = Writer::from(&composer);
        assert!(!writer.patient);
        assert_eq!(None, writer.relationship);
        assert_eq!(Some("Sam Example"), writer.name.as_deref());
    }
}

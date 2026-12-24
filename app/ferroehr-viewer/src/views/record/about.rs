// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom an entry is about (RM 1.2.0 `ENTRY.subject`).

use std::fmt;

use openehr_rm::v1_2::common::generic::party_identified::PartyIdentified;
use openehr_rm::v1_2::common::generic::party_proxy::PartyProxy;
use serde::Serialize;

/// `ENTRY.subject`): a foetus, a donor, a family member.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct About {
    /// The relationship to the patient, by its text.
    pub relationship: Option<String>,
    /// The person's name, when the entry gives one.
    pub name: Option<String>,
}

impl fmt::Debug for About {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("About").finish_non_exhaustive()
    }
}

/// `0|self|` of the openEHR group `subject relationship`.
const SELF: &str = "0";

impl About {
    /// Whom `subject` is, `None` for the patient: a `PARTY_SELF`, or a
    /// `PARTY_RELATED` whose relationship is self.
    #[must_use]
    pub fn other(subject: &PartyProxy) -> Option<Self> {
        match subject {
            PartyProxy::PartySelf(_) => None,
            PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(related)) => {
                let code = &related.relationship.defining_code;
                let own = code.code_string == SELF && code.terminology_id.value == "openehr";
                (!own).then(|| Self {
                    relationship: Some(related.relationship.value.clone()),
                    name: related.name.clone(),
                })
            }
            PartyProxy::PartyIdentified(PartyIdentified::PartyIdentified(identified)) => {
                Some(Self {
                    relationship: None,
                    name: identified.name.clone(),
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::record::Problem;
    use crate::views::record::sample::{patient, related, row};

    // RM 1.2.0 ENTRY.subject and PARTY_RELATED.relationship.
    #[test]
    fn an_entry_says_whom_it_is_about_unless_it_is_the_patient() {
        assert_eq!(None, About::other(&patient()));
        assert_eq!(
            None,
            About::other(&related("0", "self", Some("Jordan Sample")))
        );
        let mut elsewhere = related("0", "zero", None);
        if let PartyProxy::PartyIdentified(PartyIdentified::PartyRelated(one)) = &mut elsewhere {
            one.relationship.defining_code.terminology_id.value = "local".to_owned();
        }
        assert!(
            About::other(&elsewhere).is_some(),
            "0 is self in the openEHR terminology alone"
        );
        let foetus = Problem::from(row(related("3", "foetus", None), "a::b::1", &["Anaemia"]));
        let about = foetus.about.expect("another subject");
        assert_eq!(Some("foetus"), about.relationship.as_deref());
        let donor: PartyProxy = openehr_its::json::from_canonical_json(
            r#"{"_type":"PARTY_IDENTIFIED","name":"Donor 7"}"#,
        )
        .expect("a party");
        let about = About::other(&donor).expect("another subject");
        assert_eq!(Some("Donor 7"), about.name.as_deref());
    }
}

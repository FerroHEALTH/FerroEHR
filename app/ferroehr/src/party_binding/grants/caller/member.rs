// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A membership: a `PARTY_RELATIONSHIP` of its own coded `member_of`.
//!
//! Its `source` is the member, a professional's `PERSON` of a care team or
//! unit, an `ORGANISATION` of a `GROUP` such as the providers of a region, or
//! a `GROUP` of the `ORGANISATION` it belongs to, and its `target` what it is
//! a member of, with its `time_validity` as the membership's dates (RM
//! demographic `org.openehr.rm.demographic.party_relationship.adoc`). The
//! single relationship is the stored unit (draft access control package, The
//! Relationship Store, AC-7), so a party update stores one it holds as a
//! relationship of its own and its fact is about its source, the member. Why
//! one cannot be read is the refusal of its commit (`422`). Our own design
//! (#7192).

use super::care_of::CarerKind;
use super::{CallerFact, FactKind, FactValue};
use crate::party_binding::derive::container;
use crate::party_binding::grants::derive::{Bound, GrantFacts};
use crate::versioning::tree::Tree;

/// Pushes onto `facts` the membership `body`, a `PARTY_RELATIONSHIP` of its
/// own coded `member_of`, states about its source; or why it cannot be read.
pub(crate) fn read<'a, T: Tree<'a>>(body: T, facts: &mut GrantFacts) {
    let source = body
        .pointer_text("/source/id/value")
        .and_then(|id| container(&id));
    let member = body
        .pointer_text("/source/type")
        .and_then(|rm_type| CarerKind::of(&rm_type))
        .filter(|kind| *kind != CarerKind::Role);
    let target = body
        .pointer_text("/target/id/value")
        .and_then(|id| container(&id));
    let organisation =
        body.pointer_text("/target/type").as_deref() == Some(CarerKind::Organisation.rm_type());
    let refusal = match (member, source, target) {
        (Some(CarerKind::Group), Some(_), Some(_)) if !organisation => {
            "of a GROUP targets the ORGANISATION the GROUP belongs to, by a PARTY_REF of type \
             ORGANISATION"
        }
        (Some(_), Some(source), Some(team)) => {
            facts.facts.push(CallerFact {
                ordinal: 0,
                kind: FactKind::MemberOf,
                value: FactValue::Team(team),
                validity: body.get("time_validity").map(Tree::to_value),
                not_before: Bound::Open,
                not_after: Bound::Open,
                about: Some(source),
            });
            return;
        }
        (Some(_), Some(_), None) => "targets no party of this store by its container",
        _ => {
            "has as its source the member, a PERSON, an ORGANISATION or a GROUP of this store, \
             by its container"
        }
    };
    facts
        .unread
        .push(format!("a member_of relationship {refusal}"));
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 1): the canonical relationship bodies a \
              membership is read from, written as test fixtures"
)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::versioning::Kind;

    const MEMBER: &str = "0190a1bc-3a1e-72e4-b7c5-f78a24c01301";
    const TEAM: &str = "0190a1bc-3a1e-72e4-b7c5-f78a24c01308";

    fn end(rm_type: &str, id: &str) -> Value {
        json!({"id": {"_type": "HIER_OBJECT_ID", "value": id}, "namespace": "demographic",
               "type": rm_type})
    }

    fn membership(source: (&str, &str), target: (&str, &str)) -> Value {
        json!({"_type": "PARTY_RELATIONSHIP",
               "archetype_node_id": "openEHR-DEMOGRAPHIC-PARTY_RELATIONSHIP.member_of.v1",
               "name": {"_type": "DV_CODED_TEXT", "value": "member of",
                        "defining_code": {"_type": "CODE_PHRASE",
                            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr_access"},
                            "code_string": "member_of"}},
               "time_validity": {"_type": "DV_INTERVAL",
                                 "lower": {"_type": "DV_DATE", "value": "2026-11-03"},
                                 "lower_unbounded": false, "upper_unbounded": true},
               "source": end(source.0, source.1), "target": end(target.0, target.1)})
    }

    #[test]
    fn a_membership_whose_source_is_no_member_of_this_store_is_refused() {
        for (body, why) in [
            (
                membership(("ROLE", MEMBER), ("GROUP", TEAM)),
                "has as its source the member",
            ),
            (
                membership(("PERSON", "1.2.840.113619"), ("GROUP", TEAM)),
                "has as its source the member",
            ),
        ] {
            let facts = GrantFacts::of(Kind::PartyRelationship, &body);
            assert_eq!(facts.facts, Vec::new());
            assert!(facts.unread[0].contains(why), "{:?}", facts.unread);
        }
    }
}

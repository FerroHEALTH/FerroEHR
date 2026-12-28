// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a record that is no classified access names: its request, and the EHR an
//! operation changed.

use super::*;
use crate::system_log::event::AccessDomain;

/// A record that is no classified access names its request as every `RESTful`
/// pattern has it (BALP 1.1.4 `IHE.BasicAudit.Read` and
/// `IHE.BasicAudit.Query`, `entity:transaction`), and a sign-in names none.
#[test]
fn an_access_to_a_party_names_its_request() {
    let requests = |v: &serde_json::Value| -> Vec<String> {
        v["entity"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entity| entity["type"]["code"] == "XrequestId")
            .filter_map(|entity| entity["what"]["identifier"]["value"].as_str())
            .map(str::to_owned)
            .collect()
    };
    for (action, object, named) in [
        (EventActionCode::Read, ObjectClass::Demographic, true),
        (EventActionCode::Execute, ObjectClass::Query, true),
        (EventActionCode::Execute, ObjectClass::Authentication, false),
    ] {
        let mut e = event(action, object, EventOutcome::Success);
        e.object_id = Some("a-party".to_owned());
        assert_eq!(requests(&json(&e, None)), Vec::<String>::new());
        e.request_id = Some("req-7".to_owned());
        let expected: Vec<String> = named.then(|| "req-7".to_owned()).into_iter().collect();
        assert_eq!(requests(&json(&e, None)), expected, "{object:?}");
    }
}

/// The record of an administrative operation names the EHR it changed and the
/// patient behind it, and one that only read, that failed, or that touched the
/// link between a party and its EHR names neither (#8365).
#[test]
fn an_operation_names_the_ehr_it_changed_and_none_it_read() {
    const EHR: &str = "7d44b88c-4199-4bad-97dc-d78268e01398";
    let system = AccessDomain::of(ObjectClass::ApplicationActivity);
    let done = EventOutcome::Success;
    for (action, outcome, domain, named) in [
        (EventActionCode::Execute, done, system, true),
        (EventActionCode::Update, done, system, true),
        (EventActionCode::Read, done, system, false),
        (
            EventActionCode::Update,
            EventOutcome::MinorFailure,
            system,
            false,
        ),
        (
            EventActionCode::Update,
            EventOutcome::SeriousFailure,
            system,
            false,
        ),
        (EventActionCode::Update, done, AccessDomain::Linkage, false),
    ] {
        let mut e = event(action, ObjectClass::ApplicationActivity, outcome);
        e.domain = domain;
        e.ehr_id = Some(EHR.to_owned());
        let entities = json(&e, Some("patient-7"))["entity"].to_string();
        let case = format!("{action:?} {outcome:?} {domain:?}: {entities}");
        assert_eq!(entities.contains(EHR), named, "{case}");
        assert_eq!(entities.contains("patient-7"), named, "{case}");
    }
}

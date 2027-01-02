// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The record of an override of the EHDS Art. 10 opt-out by a read of a party, which names no
//! EHR in its path (#8920, Regulation (EU) 2025/327 Art. 10(2), `docs/law/eu/ehds/text.html`).

use http::StatusCode;
use serde_json::{Value, json};

use crate::access_opt_out_override_http::overrides;
use crate::common::{BASE, EXT};
use crate::hospital::build::{directive, eva_directives, settle, world};
use crate::hospital::world::{ROOT, World, call, call_matching, capability, client, term};

/// The controller's policy changed so that an access service may state an emergency, which
/// lifts the rule that refuses every system it does not name.
async fn emergency_of_the_access_services(world: &World) {
    let uri = format!("{EXT}/admin/access_policy");
    let current = call(&world.app, ROOT, "GET", &uri, None, None).await;
    assert_eq!(current.status, StatusCode::OK, "{}", current.body);
    let mut policy: Value = current.json();
    policy["justifications"][0]["applies_to"]
        .as_array_mut()
        .expect("the emergency names whom it applies to")
        .push(json!({ "_type": "ACCESS_ACTOR_SCOPE", "caller_kind": term("access_service") }));
    let refusing = policy["rules"]
        .as_array_mut()
        .and_then(|rules| rules.last_mut())
        .expect("the rule on the systems");
    assert!(
        refusing["applies_to"]
            .to_string()
            .contains("access_service")
    );
    refusing["emergency_override"] = json!(true);
    let changed = call_matching(&world.app, ROOT, ("PUT", &uri), &world.policy, &policy).await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
}

/// Eva's `PERSON` shows her care relationships to an access service in an emergency alone, and
/// the read that shows them records the override against her record.
#[tokio::test]
async fn a_party_read_that_reveals_an_opted_out_ehr_records_the_override() {
    let mut world = Box::pin(world()).await;
    emergency_of_the_access_services(&world).await;
    let held = [
        capability("access_service", &[]),
        capability("access_demographic", &[]),
    ];
    client(&world.app, ROOT, ("border", None), &held).await;
    let opt_out = directive("opt_out", "deny", &json!({ "emergency_override": true }));
    let opted = eva_directives(&world, None, &[opt_out]);
    settle(&mut world, &opted).await;
    let eva = format!("{BASE}/demographic/person/{}", world.eva);
    let caller = "client:border";

    let ordinary = call(&world.app, caller, "GET", &eva, Some("TREAT"), None).await;
    assert_eq!(ordinary.status, StatusCode::OK, "{}", ordinary.body);
    assert!(
        !ordinary.body.contains("under_care_of"),
        "{}",
        ordinary.body
    );
    assert_eq!(overrides(&world.pool).await, Vec::new());

    let emergency = call(&world.app, caller, "GET", &eva, Some("ETREAT"), None).await;
    assert_eq!(emergency.status, StatusCode::OK, "{}", emergency.body);
    assert!(
        emergency.body.contains("under_care_of"),
        "{}",
        emergency.body
    );
    let recorded: Vec<String> = overrides(&world.pool)
        .await
        .into_iter()
        .map(|(ehr, _, _)| ehr)
        .collect();
    assert_eq!(recorded, std::slice::from_ref(&world.ehr));
}

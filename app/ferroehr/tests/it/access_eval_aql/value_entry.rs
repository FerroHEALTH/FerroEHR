// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An access rule holds in a statement entered by a value beside an archetype
//! (`ferroehr::aql::sql::range`, #8473): the look counts rows whoever may read them,
//! and the statement that follows serves the caller's own alone. The rules are the
//! draft access control's; no openEHR spec governs access paths: our own design.

use super::*;
use crate::aql_range_beside_archetype::{Statements, answers};
use crate::fixtures::observation_composition;

/// The magnitude few compositions hold.
const RARE: f64 = 900.0;
/// The archetype of the entries.
const NAMED: &str = "openEHR-EHR-OBSERVATION.minimal.v1";
/// The path of the magnitude.
const MAGNITUDE: &str = "o/data[at0001]/events[at0002]/data[at0003]/items[at0004]/value/magnitude";

/// The compositions of EHR `index` with [`RARE`], beside twenty with another value.
async fn seeded(world: &World, index: usize) -> Vec<String> {
    let ehr = world.ehrs[index].0;
    let mut rare = Vec::new();
    for number in 0..22_u8 {
        let magnitude = if number < 2 { RARE } else { f64::from(number) };
        let written = world
            .svc
            .create_composition(
                ehr,
                uv(&observation_composition("reading", magnitude), "249", None),
            )
            .await
            .expect("the reading commits");
        if number < 2 {
            rare.push(written.vo_id.0.to_string());
        }
    }
    rare
}

/// The condition of `ask` over the classes of `world`.
async fn condition_of(world: &World, ask: &Ask) -> AccessCondition {
    let classes = world.svc.ehr_access_classes().await.expect("the classes");
    let access = request_of(ask);
    Box::pin(with_request_access(Arc::clone(&access), async {
        access.condition(
            &classes,
            care_of(world, ask, CareForm::Census),
            OptOuts::Lifted,
        )
    }))
    .await
}

/// Asserts that `ask` reads `expected` of the rare readings in a statement entered by
/// the value, in one entered by the archetype and from the executor, and counts them.
async fn assert_entered(world: &World, ask: &Ask, mut expected: Vec<String>, case: &str) {
    let pool = world.db.pool();
    let from = format!(
        "FROM EHR e CONTAINS COMPOSITION c CONTAINS OBSERVATION o[{NAMED}] \
         WHERE {MAGNITUDE} = {RARE}"
    );
    let page = format!("SELECT c/uid/value {from} ORDER BY {MAGNITUDE}");
    let count = format!("SELECT COUNT(o) {from}");
    for aql in [&page, &count] {
        let statements = Statements::of(aql).under(condition_of(world, ask).await);
        assert!(
            statements.entered(&pool).await,
            "{case}: {aql} enters by the value"
        );
        assert_eq!(
            answers(&pool, statements.by_value()).await,
            answers(&pool, statements.by_archetype()).await,
            "{case}: {aql}: the entry changes no row"
        );
    }
    expected.sort();
    assert_eq!(
        sorted_ids(world, ask, &page).await,
        expected,
        "{case}: the rows"
    );
    let counted = rows(world, ask, &count, None).await;
    assert_eq!(counted[0][0], json!(expected.len()), "{case}: the count");
}

/// A restricted composition, an EHR opted out, a rule on the archetype and a care
/// relationship that is missing each leave a statement entered by the value.
#[tokio::test]
async fn a_rule_holds_in_a_statement_entered_by_a_value() {
    let world = Box::pin(World::new()).await;
    let mut rare = Vec::new();
    for index in 0..3 {
        rare.push(seeded(&world, index).await);
    }
    crate::storage_plans::analyze_as_autovacuum(&world.db.pool()).await;
    let all = rare.concat();
    assert_entered(&world, &Ask::professional(&world), all.clone(), "no rule").await;

    let mut in_care = Ask::professional(&world);
    in_care.policy = Some(policy(&json!({ "care_relationship_required": true })));
    assert_entered(&world, &in_care, Vec::new(), "no care relationship").await;
    in_care.cared = vec![world.subject(0)];
    assert_entered(&world, &in_care, rare[0].clone(), "one subject in care").await;

    let restricted = directive(
        "restriction",
        "deny",
        &json!({ "data": [{ "objects": [object_ref(&rare[1][0])] }] }),
    );
    world
        .settings(1, &settings("open", &[restricted], &[]))
        .await;
    let archetype =
        json!({ "_type": "ARCHETYPE_ID", "value": "openEHR-EHR-COMPOSITION.minimal.v1" });
    let by_archetype = directive(
        "restriction",
        "deny",
        &json!({ "data": [{ "archetypes": [archetype] }] }),
    );
    let opted_out = directive("opt_out", "deny", &json!({}));
    world
        .settings(2, &settings("open", &[by_archetype, opted_out], &[]))
        .await;
    let expected = [rare[0].clone(), vec![rare[1][1].clone()]].concat();
    for (kind, case) in [
        (CallerKind::Professional, "a professional"),
        (CallerKind::AccessService, "an access service"),
    ] {
        assert_entered(&world, &Ask::of(&world, kind), expected.clone(), case).await;
    }
}

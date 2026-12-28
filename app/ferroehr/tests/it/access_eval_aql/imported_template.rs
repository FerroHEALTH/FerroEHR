// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A rule on a template judges a composition copied from another system by the
//! template its content states, whether this server holds that template or not, in
//! a query and in a named read. The scope is `ACCESS_DATA_SCOPE.templates` of the
//! draft access control; no openEHR spec governs the storage it reads.

use super::*;
use crate::service_import_notices::{exported_with_a_composition, extract_of, with_compositions};
use ferroehr::service::ehr::scope::Unscoped;

/// A template no server of these tests holds.
pub(super) const ABSENT: &str = "Invented.Absent.v1";

/// Imports an EHR whose one composition states `template` into `world`, and
/// returns its place among the EHRs and the composition's id.
pub(super) async fn import(world: &mut World, template: &str) -> (usize, String) {
    let (_source_db, source) = crate::fixtures::service().await;
    let (ehr, exported) = Box::pin(exported_with_a_composition(&source)).await;
    let stating = with_compositions(&exported, |data| {
        data["archetype_details"]["template_id"] =
            json!({ "_type": "TEMPLATE_ID", "value": template });
    });
    Box::pin(world.svc.import_ehr(None, extract_of(&stating), &Unscoped))
        .await
        .expect("the import");
    let id: uuid::Uuid = sqlx::query_scalar(
        "SELECT vo_id FROM clinical.vo_head WHERE ehr_id = $1 AND kind = 'COMPOSITION'",
    )
    .bind(ehr.0)
    .fetch_one(&world.db.pool())
    .await
    .expect("the imported composition");
    world
        .ehrs
        .push((ehr, uuid::Uuid::now_v7(), vec![id.to_string()]));
    (world.ehrs.len() - 1, id.to_string())
}

/// Settings of one directive of `kind` and `effect` on `template`.
pub(super) fn on_template(default: &str, kind: &str, effect: &str, template: &str) -> Value {
    let scope = json!({ "data": [{ "templates": [template] }] });
    settings(default, &[directive(kind, effect, &scope)], &[])
}

/// Whether a query and a named read of `ask` serve the composition `id` of EHR
/// `index`; both give one answer.
async fn served(world: &World, ask: &Ask, index: usize, id: &str) -> bool {
    let queried = sorted_ids(world, ask, UNLINKED)
        .await
        .iter()
        .any(|read| read == id);
    let named = world.reads(ask, index, id).await;
    assert_eq!(queried, named, "a query and a named read answer alike");
    queried
}

/// Leaves the rows as an earlier candidate's import writes them, which name no
/// template, and no name a copied composition stated.
async fn rows_as_the_candidate_imports_them(world: &World) {
    for statement in [
        "UPDATE clinical.version SET template_id = NULL",
        "UPDATE clinical.vo_head SET template_id = NULL",
        "DELETE FROM clinical.template_ref WHERE NOT provisioned",
    ] {
        sqlx::query(statement)
            .execute(&world.db.pool())
            .await
            .expect("the rows lose their template");
    }
}

/// Runs the migration that lists the compositions without a template.
async fn list_as_the_migration_does(world: &World) {
    let mut conn = ferroehr::db::acquire::acquire(&world.db.pool())
        .await
        .expect("a connection");
    let mut tx = sqlx::Connection::begin(&mut *conn)
        .await
        .expect("a transaction");
    for script in [
        "SET LOCAL search_path = clinical, ext, public",
        include_str!("../../../migrations/clinical/0035_stated_template_list.sql"),
    ] {
        sqlx::raw_sql(script)
            .execute(&mut *tx)
            .await
            .expect("the migration runs");
    }
    tx.commit().await.expect("the commit");
}

/// Whether the composition `id` is on the list the start fills.
async fn listed(world: &World, id: &str) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM clinical.version_without_template WHERE vo_id = $1::uuid)",
    )
    .bind(id)
    .fetch_one(&world.db.pool())
    .await
    .expect("the list")
}

/// A restriction on a template this server does not hold withholds the imported
/// composition that states it, and one on another template does not.
#[tokio::test]
async fn a_restriction_on_a_template_covers_an_imported_composition() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let ask = Ask::professional(&world);
    assert!(
        served(&world, &ask, index, &id).await,
        "no rule, no refusal"
    );

    let covering = on_template("open", "restriction", "deny", &ABSENT.to_uppercase());
    world.settings(index, &covering).await;
    assert!(
        !served(&world, &ask, index, &id).await,
        "the restriction covers the template the copy states, in any case"
    );
}

/// A restriction on another template leaves the imported composition readable.
#[tokio::test]
async fn a_restriction_on_another_template_passes_an_imported_composition() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let ask = Ask::professional(&world);
    let other = on_template("open", "restriction", "deny", "Invented.Other.v1");
    world.settings(index, &other).await;
    assert!(served(&world, &ask, index, &id).await);
}

/// The start brings a composition an earlier candidate imported under the
/// restriction on its template, in a query and in a named read, and a second start
/// finds nothing to do.
#[tokio::test]
async fn a_start_brings_an_imported_composition_under_a_template_scope() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let ask = Ask::professional(&world);
    let covering = on_template("open", "restriction", "deny", ABSENT);
    world.settings(index, &covering).await;
    rows_as_the_candidate_imports_them(&world).await;
    assert!(
        served(&world, &ask, index, &id).await,
        "the rows name no template for the restriction to cover"
    );

    list_as_the_migration_does(&world).await;
    assert!(listed(&world, &id).await, "the migration lists the object");
    let filled = world.svc.fill_stated_templates().await.expect("the step");
    assert!(filled >= 1, "the imported version is filled");
    assert!(!served(&world, &ask, index, &id).await);

    assert!(!listed(&world, &id).await, "the object is off the list");
    let again = world.svc.fill_stated_templates().await.expect("the step");
    assert_eq!(again, 0, "a second start fills nothing");
}

/// A rule covers what any entry of its `data` covers: one that names an object beside
/// one that names a template refuses both, and no other object (draft BMM
/// `ACCESS_DIRECTIVE.data`).
#[tokio::test]
async fn an_entry_of_objects_adds_to_the_entry_of_a_template() {
    let mut world = Box::pin(World::new()).await;
    let (index, id) = import(&mut world, ABSENT).await;
    let beside = world
        .svc
        .create_composition(world.ehrs[index].0, uv(&composition("beside"), "249", None))
        .await
        .expect("the composition commits")
        .vo_id
        .0
        .to_string();
    let ask = Ask::professional(&world);
    let refusing = |data: Value| {
        settings(
            "open",
            &[directive("restriction", "deny", &json!({ "data": data }))],
            &[],
        )
    };
    let both = json!([{ "templates": [ABSENT] }, { "objects": [object_ref(&beside)] }]);
    world.settings(index, &refusing(both)).await;
    assert!(!served(&world, &ask, index, &id).await, "by its template");
    assert!(!served(&world, &ask, index, &beside).await, "by its id");
}

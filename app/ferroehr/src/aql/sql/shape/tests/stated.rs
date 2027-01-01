// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the text of a search over the population states, and how many such texts run
//! by name (#8870).

use std::sync::Arc;

use super::{ctx, plan, prepared};
use crate::access_eval::condition::AccessCondition;
use crate::aql::ir::{ParamValue, Params};
use crate::aql::lineage::ArchetypeLineage;
use crate::aql::sql::shape::Shapes;

/// A search over the population states what the query names: the template as the
/// store holds it, and a page size once nothing else is bound. A value of a record
/// stays bound (#8870).
#[test]
fn a_population_search_states_only_what_the_query_names() {
    let held = [r"it's \ $1".to_owned(), "lab results".to_owned()].into();
    let lineage = Arc::new(ArchetypeLineage::default().with_templates(held));
    let text = |aql: &str, template: &str, limit: i64| {
        let ir = plan(aql);
        let params = Params::default()
            .with("template", ParamValue::Str(template.to_owned()))
            .with("name", ParamValue::Str("Jansen".to_owned()));
        let mut ctx = ctx(AccessCondition::default(), &lineage);
        ctx.limit = Some(limit);
        let shapes = Shapes::new(&ir);
        for _ in 0..2 {
            prepared(&shapes, &ir, &params, &ctx);
        }
        let bound = prepared(&shapes, &ir, &params, &ctx);
        assert!(bound.shaped, "{aql} runs by name");
        bound.sql.to_string()
    };
    let by = "SELECT c FROM EHR e CONTAINS COMPOSITION c \
              WHERE c/archetype_details/template_id/value = $template";
    let lab = text(by, "lab results", 100);
    assert!(
        lab.contains("= 'lab results'") && lab.contains("LIMIT 100"),
        "{lab}"
    );
    let odd = text(by, r"it's \ $1", 100);
    assert!(odd.contains(r"= E'it\'s \\ $1'"), "{odd}");
    let unknown = text(by, "Jansen", 100);
    assert!(
        !unknown.contains("Jansen") && !unknown.contains("LIMIT 100"),
        "{unknown}"
    );
    let other = text(by, "lab results", 37);
    assert!(!other.contains("LIMIT 37"), "{other}");
    let named = text(
        &format!("{by} AND c/name/value = $name"),
        "lab results",
        100,
    );
    assert!(named.contains("'lab results'"), "{named}");
    assert!(
        !named.contains("Jansen") && !named.contains("LIMIT 100"),
        "{named}"
    );
    let archetype = text(
        "SELECT c FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]",
        "",
        50,
    );
    assert!(
        archetype.contains("'encounter'") && !archetype.contains("LIMIT 50"),
        "{archetype}"
    );
    let inside = text(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.lab.v1]",
        "",
        50,
    );
    assert!(
        inside.contains("'lab'") && inside.contains("LIMIT 50"),
        "{inside}"
    );
    let uids = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let listed = text(uids, "", 50);
    assert!(listed.contains("LIMIT 50"), "{listed}");
    let ordered = text(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value = $template \
         ORDER BY c/context/start_time/value DESC",
        "lab results",
        50,
    );
    assert!(
        !ordered.contains("lab results")
            && !ordered.contains("LIMIT 50")
            && ordered.contains(r#""kind" IN ($"#)
            && ordered.contains(r#""is_queryable" = $"#),
        "{ordered}"
    );
    let by_value = text(
        "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c \
         CONTAINS ELEMENT el WHERE el/value/value = $name",
        "",
        50,
    );
    assert!(
        !by_value.contains("LIMIT 50") && !by_value.contains("<> '523'"),
        "{by_value}"
    );
}

/// Of the texts that name a template a bounded number runs by name, and a text
/// already admitted stays so (#8870).
#[test]
fn a_bounded_number_of_template_texts_runs_by_name() {
    let id = |n: usize| format!("template {n}");
    let lineage = Arc::new(ArchetypeLineage::default().with_templates((0..400).map(id).collect()));
    let ir = plan(
        "SELECT c FROM EHR e CONTAINS COMPOSITION c \
         WHERE c/archetype_details/template_id/value = $template",
    );
    let shapes = Shapes::new(&ir);
    let runs_by_name = |n: usize| {
        let params = Params::default().with("template", ParamValue::Str(id(n)));
        let ctx = ctx(AccessCondition::default(), &lineage);
        for _ in 0..2 {
            prepared(&shapes, &ir, &params, &ctx);
        }
        prepared(&shapes, &ir, &params, &ctx).shaped
    };
    let most = crate::aql::lineage::stated::MOST;
    assert_eq!((0..400).filter(|n| runs_by_name(*n)).count(), most);
    assert!(runs_by_name(0), "the first text keeps its place");
    assert!(!runs_by_name(399), "a late one finds none");
}

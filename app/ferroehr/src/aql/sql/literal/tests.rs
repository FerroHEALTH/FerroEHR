// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a statement's text may state, and how it is quoted (#8870).

use std::collections::BTreeSet;

use sea_query::{Expr, PostgresQueryBuilder, Query};

use super::{archetype_part, archetype_parts, class, class_or_bound, quote, template};
use crate::aql::lineage::ArchetypeLineage;

/// The text and the number of bound values of `SELECT <expr>`.
fn written(expr: Expr) -> (String, usize) {
    let (sql, values) = Query::select().expr(expr).build(PostgresQueryBuilder);
    (sql, values.0.len())
}

/// A store that holds a template under each of `ids`.
fn storing(ids: &[&str]) -> ArchetypeLineage {
    let ids: BTreeSet<String> = ids.iter().map(|id| (*id).to_owned()).collect();
    ArchetypeLineage::default().with_templates(ids)
}

#[test]
fn a_constant_is_quoted_by_the_rule_of_quote_literal() {
    for (text, constant) in [
        ("Vital signs", "'Vital signs'"),
        ("O'Neill", "'O''Neill'"),
        ("' OR true --", "''' OR true --'"),
        (r"a\b", r"E'a\\b'"),
        (r"\'; DROP TABLE ehr; --", r"E'\\''; DROP TABLE ehr; --'"),
        ("Größe ☃ 血圧", "'Größe ☃ 血圧'"),
        ("costs $1 or ? {x}", "'costs $1 or ? {x}'"),
        ("", "''"),
    ] {
        assert_eq!(quote(text), constant);
    }
}

#[test]
fn a_template_id_is_stated_only_as_the_store_holds_it() {
    let long = "x".repeat(20_000);
    let held = ["Vital signs", "it's", r"a\b", "血圧 $1 ?", long.as_str()];
    let store = storing(&held);
    for id in held {
        let stated = template(id, &store).expect("the store holds it");
        assert_eq!(written(stated), (format!("SELECT {}", quote(id)), 0));
    }
    for id in ["vital signs", "Vital signs ", "", "Jansen", "it''s"] {
        assert!(template(id, &store).is_none(), "{id:?} is held by no store");
    }
    assert!(template("Vital signs", &ArchetypeLineage::default()).is_none());
}

#[test]
fn a_part_no_archetype_id_has_stays_bound() {
    for part in [
        "encounter",
        "openehr-ehr-composition",
        "problem_list-",
        "org.x::%",
    ] {
        assert_eq!(
            written(archetype_part(part)),
            (format!("SELECT {}", quote(part)), 0)
        );
    }
    for part in ["", "it's", "a b", "größe", "x;y", "$1", "x\u{0}"] {
        assert_eq!(written(archetype_part(part)), ("SELECT $1".to_owned(), 1));
    }
    let parts = |parts: &[&str]| -> Vec<String> { parts.iter().map(|p| (*p).to_owned()).collect() };
    assert_eq!(
        written(archetype_parts(&parts(&["a", "b-c"]))),
        ("SELECT ARRAY['a', 'b-c']::text[]".to_owned(), 0)
    );
    assert_eq!(
        written(archetype_parts(&parts(&["a", "b'"]))).1,
        1,
        "one bound list"
    );
}

#[test]
fn a_class_is_stated_only_when_the_model_has_it() {
    assert_eq!(
        written(class("COMPOSITION").expect("a class")),
        ("SELECT 'COMPOSITION'".to_owned(), 0)
    );
    for name in ["", "composition", "PATIENT_JANSEN", "COMPOSITION'"] {
        assert!(class(name).is_none(), "{name:?} is no class");
        assert_eq!(written(class_or_bound(name)).1, 1, "{name:?} stays bound");
    }
}

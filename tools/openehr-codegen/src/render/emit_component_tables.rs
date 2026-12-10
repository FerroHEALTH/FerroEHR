// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The class tables of the component crates (`openehr-proc`, `openehr-cds`):
//! one `model.rs` per generation, in the RM table's shape, so the archetype
//! validator can extend the RM with a component's classes
//! (`AM/docs/AOM2/master11-rm_adaptation.adoc`).

use crate::load::bmm::BmmSchema;
use crate::plan::composition::{self, ComposedGeneration};
use crate::render::emit::GenFile;
use crate::render::emit_rm_model::{self, TableSpec};

/// The composition keys whose generations carry a class table.
const COMPONENTS: &[&str] = &["proc", "cds"];

/// The dependency keys the extended RM already carries.
// NOTE: `ExtendedRmModel` falls back to the RM 1.2.0 table, which holds BASE and RM.
const RM_COVERED: &[&str] = &["base", "rm"];

/// The `model.rs` of generation `g` of composition `key`, or `None` for a
/// composition that carries no class table.
///
/// # Errors
/// Returns an error when an included schema cannot be loaded or a class
/// does not fit the table ([`emit_rm_model::class_table_file`]).
pub(crate) fn component_table(
    key: &str,
    g: &ComposedGeneration,
) -> Result<Option<GenFile>, Box<dyn std::error::Error>> {
    if !COMPONENTS.contains(&key) {
        return Ok(None);
    }
    let unit = g.unit()?;
    let included: Vec<(&str, Vec<BmmSchema>)> = g
        .spec
        .model_deps
        .iter()
        .filter(|dep| !RM_COVERED.contains(&dep.key))
        .map(|dep| {
            Ok((
                dep.key,
                composition::generation_dep_schemas(std::slice::from_ref(dep))?,
            ))
        })
        .collect::<Result<_, Box<dyn std::error::Error>>>()?;
    let own = &unit.schema;
    let mut tables = vec![TableSpec {
        name: "TABLE".to_string(),
        doc: format!(
            "The classes and enumerations of the {} {} BMM, in name order.",
            own.schema_name.to_uppercase(),
            own.rm_release
        ),
        schema: own,
    }];
    for (dep_key, schemas) in &included {
        for schema in schemas {
            tables.push(TableSpec {
                name: format!("{}_TABLE", dep_key.to_uppercase()),
                doc: format!(
                    "The classes and enumerations of the {} {} BMM the {} BMM includes, \
                     which no RM release carries, in name order.",
                    schema.schema_name.to_uppercase(),
                    schema.rm_release,
                    own.schema_name.to_uppercase()
                ),
                schema,
            });
        }
    }
    let schemas: Vec<&BmmSchema> = std::iter::once(own).chain(&g.dep_schemas).collect();
    let module_doc = format!(
        "The class tables of {} {} in the shape of the RM class table.\n\
         \n\
         They extend the openEHR RM 1.2.0 for the archetype validator. The {} BMM\n\
         includes {};\n\
         the RM 1.2.0 table answers for the BASE and RM classes it reaches.",
        own.schema_name.to_uppercase(),
        own.rm_release,
        own.schema_name.to_uppercase(),
        own.includes
            .iter()
            .map(|id| format!("`{id}`"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let body = emit_rm_model::class_table_file(
        &unit.model,
        &schemas,
        &tables,
        "openehr_rm::v1_2::model",
        "emit",
        &module_doc,
    )?;
    Ok(Some(GenFile {
        path: format!("{}/model.rs", g.spec.module),
        body,
    }))
}

#[cfg(test)]
mod tests {
    use super::component_table;
    use crate::plan::composition::compose;

    /// The table file of the current generation of composition `key`.
    fn table(key: &str) -> String {
        let c = compose(key).expect("the composition loads");
        component_table(key, c.current())
            .expect("the table renders")
            .expect("a component table")
            .body
    }

    #[test]
    fn the_proc_table_holds_every_own_class_and_the_included_lang() {
        let body = table("proc");
        assert!(body.contains("pub static TABLE: ClassTable"));
        assert!(body.contains("pub static LANG_TABLE: ClassTable"));
        for class in [
            "TASK_PLAN",
            "DECISION_GROUP",
            "EXECUTION_TYPE",
            "TYPE_DEF_BOOLEAN",
        ] {
            assert!(body.contains(&format!("name: {class:?},\n")), "{class}");
        }
    }

    #[test]
    fn the_cds_table_has_no_included_table() {
        let body = table("cds");
        assert!(body.contains("pub static TABLE: ClassTable"));
        assert!(!body.contains("_TABLE: ClassTable"));
        assert!(body.contains("name: \"GUIDELINE\",\n"));
    }

    #[test]
    fn an_rm_composition_has_no_component_table() {
        let c = compose("rm").expect("the composition loads");
        assert!(
            component_table("rm", c.current())
                .expect("no error")
                .is_none()
        );
    }
}

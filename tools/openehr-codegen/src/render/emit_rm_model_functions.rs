// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The function half of `emit-rm-model`: each class's BMM functions with
//! their full signatures (`RmClass::functions`), beside the attribute rows
//! [`super::emit_rm_model`] renders.

use crate::analyze::Model;
use crate::load::bmm::{BmmClass, BmmPropKind};
use crate::load::bmm_function::BmmFunction;
use crate::render::emit_rm_model::{TypeRefModel, type_ref, type_ref_lit};
use std::collections::BTreeMap;

/// One function signature (`BMM_FUNCTION`), every type resolved in the
/// class's scope.
pub(super) struct FunctionModel {
    name: String,
    /// The formal parameters, name and type, in declaration order.
    parameters: Vec<(String, TypeRefModel)>,
    result: TypeRefModel,
    is_nullable: bool,
}

/// The functions of `class` and its ancestors, ancestor first, a redefinition
/// replacing the inherited one in place.
pub(super) fn flattened_functions<'a>(model: &'a Model, class: &BmmClass) -> Vec<&'a BmmFunction> {
    fn gather<'a>(
        model: &'a Model,
        name: &str,
        order: &mut Vec<String>,
        map: &mut BTreeMap<String, &'a BmmFunction>,
    ) {
        let Some(class) = model.get(name) else {
            return;
        };
        for anc in &class.ancestors {
            gather(model, anc, order, map);
        }
        for f in &class.functions {
            if map.insert(f.name.clone(), f).is_none() {
                order.push(f.name.clone());
            }
        }
    }
    let mut order = Vec::new();
    let mut map = BTreeMap::new();
    gather(model, &class.name, &mut order, &mut map);
    order.into_iter().filter_map(|n| map.remove(&n)).collect()
}

/// The flattened function signatures of `class` (`BMM_FUNCTION`), ancestor
/// first, each parameter and result type resolved in `class`'s scope; a
/// function the BMM gives no result is left out, as a procedure.
pub(super) fn functions_of(model: &Model, class: &BmmClass) -> Vec<FunctionModel> {
    flattened_functions(model, class)
        .into_iter()
        .filter_map(|f| {
            let result = f.result.as_ref()?;
            Some(FunctionModel {
                name: f.name.clone(),
                parameters: f
                    .parameters
                    .iter()
                    .map(|p| (p.name.clone(), kind_ref(model, &class.name, &p.kind)))
                    .collect(),
                result: kind_ref(model, &class.name, result),
                is_nullable: f.is_nullable,
            })
        })
        .collect()
}

/// A property-shaped type as one reference: a container is its container
/// type with the item as its one argument (`List<Any>`).
fn kind_ref(model: &Model, concrete: &str, kind: &BmmPropKind) -> TypeRefModel {
    match kind {
        BmmPropKind::Single(t) => type_ref(model, concrete, t),
        BmmPropKind::Container {
            container_type,
            item,
            ..
        } => TypeRefModel {
            name: container_type.clone(),
            formal: None,
            params: vec![type_ref(model, concrete, item)],
        },
    }
}

/// Render one `RmFunction { … },` row of a function table.
pub(super) fn function_lit(f: &FunctionModel) -> String {
    let mut parameters = String::from("[");
    for (i, (name, t)) in f.parameters.iter().enumerate() {
        if i > 0 {
            parameters.push_str(", ");
        }
        parameters.push_str(&format!(
            "RmParameter {{ name: {name:?}, param_type: {} }}",
            type_ref_lit(t)
        ));
    }
    parameters.push(']');
    format!(
        "            RmFunction {{ name: {:?}, parameters: &{parameters}, result: {}, is_nullable: {} }},\n",
        f.name,
        type_ref_lit(&f.result),
        f.is_nullable,
    )
}

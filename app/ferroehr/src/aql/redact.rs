// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The controller's exclusions and the record's confidentiality marking,
//! withheld from a query by a reader of the `EHR_ACCESS` settings who may not
//! read them.
//!
//! Draft access control, The Decision Procedure, Reading and Writing the
//! Settings, item 3: a cell that serves a whole `EHR_ACCESS` or its
//! `settings` is served without `exclusions` to anyone but the controller, and
//! without `marking` to a reader who is not the subject either. No path below
//! `settings` resolves, since RM `ACCESS_CONTROL_SETTINGS` declares no
//! attribute, so no predicate or projection reads either itself. No openEHR
//! spec governs this: our own design (#6165).

use super::cell::Cell;
use super::ir::{LeafPath, PathTarget, QueryIr, SelectValue, Source};
use crate::service::ehr::access_view;

/// The RM type whose settings carry both.
const EHR_ACCESS: &str = "EHR_ACCESS";

/// Serves every cell of `rows` that holds a whole `EHR_ACCESS` or its
/// `settings`, by the SELECT columns of `ir`, without the members `withheld`
/// of the settings; a cell that carries none of them stays as it is.
pub fn strip_cells(ir: &QueryIr, withheld: &[&str], rows: &mut Vec<Vec<Cell>>) {
    if withheld.is_empty() {
        return;
    }
    let carriers: Vec<(usize, bool)> = ir
        .select
        .iter()
        .enumerate()
        .filter_map(|(i, column)| match &column.value {
            SelectValue::Path(PathTarget::Data(leaf)) => {
                carrier(&ir.sources, leaf).map(|whole| (i, whole))
            }
            _ => None,
        })
        .collect();
    if carriers.is_empty() {
        return;
    }
    let mut stripped = false;
    for row in rows.iter_mut() {
        for (i, whole) in &carriers {
            let Some(cell) = row.get_mut(*i) else {
                continue;
            };
            let mut value = cell.to_value();
            let removed = if *whole {
                access_view::leave_out_of_object(&mut value, withheld)
            } else {
                access_view::leave_out(&mut value, withheld)
            };
            if removed {
                *cell = Cell::of_jsonb(&value);
                stripped = true;
            }
        }
    }
    if ir.distinct && stripped {
        // NOTE: our own design (#6165), rows that differ only by a withheld member read as one.
        let mut seen: Vec<Vec<Cell>> = Vec::with_capacity(rows.len());
        rows.retain(|row| {
            let first = !seen.contains(row);
            if first {
                seen.push(row.clone());
            }
            first
        });
    }
}

/// Whether the source of `leaf` can be an `EHR_ACCESS`.
fn of_ehr_access(sources: &[Source], leaf: &LeafPath) -> bool {
    matches!(sources.get(leaf.source.0), Some(Source::Rm(source)) if source.rm_type.contains(EHR_ACCESS))
}

/// Whether `leaf` serves a whole `EHR_ACCESS` (`Some(true)`) or its
/// `settings` (`Some(false)`); `None` for any other path.
fn carrier(sources: &[Source], leaf: &LeafPath) -> Option<bool> {
    if !leaf.anchor.is_empty() || !of_ehr_access(sources, leaf) {
        return None;
    }
    match leaf.fragment.as_slice() {
        [] => Some(true),
        [step] if step.name == "settings" => Some(false),
        _ => None,
    }
}

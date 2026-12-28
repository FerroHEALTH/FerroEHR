// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the access condition of a query admits some objects of an EHR and not
//! others. No openEHR spec governs this: our own design.

use sea_query::{Expr, ExprTrait as _};

use super::access::{by_settings, verdict_branches};
use super::fold::simplified;
use crate::access_eval::condition::{AccessCondition, VerdictPair};
use crate::access_eval::scope::Pred;

/// Whether some verdict of `condition` admits some objects of an EHR and
/// not others, so [`super::access::on_ehr_id`] does not state who reads one object of it.
pub(super) fn judges_objects(condition: &AccessCondition) -> bool {
    if let Some(pinned) = condition.pinned() {
        return reads_object(&simplified(&pinned.admitted));
    }
    condition.groups().is_some_and(|groups| {
        std::iter::once(&groups.closed)
            .chain(groups.groups.iter().map(|(_, pair)| pair))
            .chain(&groups.default)
            .flat_map(|pair| [&pair.cared, &pair.uncared])
            .any(|verdict| reads_object(&simplified(&verdict.admitted())))
    })
}

/// Whether some objects of the EHR `target` are admitted and others not, by the
/// verdict of its class; `None` when no verdict of `condition` does so.
pub(super) fn judged_by_object(condition: &AccessCondition, target: &Expr) -> Option<Expr> {
    if !judges_objects(condition) {
        return None;
    }
    let Some(condition) = condition.groups() else {
        return Some(Expr::val(true));
    };
    let judged = |pair: &VerdictPair| {
        let [cared, uncared] =
            [&pair.cared, &pair.uncared].map(|v| reads_object(&simplified(&v.admitted())));
        let in_care = || super::care::cared(condition, target.clone());
        match (cared, uncared) {
            (true, true) => Some(Expr::val(true)),
            (true, false) => Some(in_care()),
            (false, true) => Some(in_care().not()),
            (false, false) => None,
        }
    };
    let with = verdict_branches(condition, |pair, _| judged(pair));
    let without = condition.default.as_deref().and_then(judged);
    Some(by_settings(
        condition,
        target.clone(),
        with,
        Some(without.unwrap_or_else(|| Expr::val(false))),
    ))
}

/// Whether `pred` reads a fact of the object.
fn reads_object(pred: &Pred) -> bool {
    match pred {
        Pred::Data(..) | Pred::InEpisodes(_) | Pred::Covered(_) => true,
        Pred::True | Pred::False | Pred::Ehr(_) | Pred::Care(_) => false,
        Pred::Not(inner) => reads_object(inner),
        Pred::All(preds) | Pred::Any(preds) => preds.iter().any(reads_object),
    }
}

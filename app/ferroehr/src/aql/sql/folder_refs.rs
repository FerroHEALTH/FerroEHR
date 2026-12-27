// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `items` of a `FOLDER` a statement reads, without the references to
//! objects the request may not read.
//!
//! `FOLDER.items` names versioned objects (RM common `folder.adoc`), so a
//! path into it, in the projection or a condition, would name an object no
//! row of the query may come from. The fragment such a path reads leaves the
//! reference out where the statement opens the list, judged by the predicates
//! every head row carries ([`super::gates::Gates::on_head`]), and the stored
//! columns the statement hands to the executor ([`super::project`]) hold no
//! `items` at all.
//! A whole folder served as a cell is filtered once it is read
//! (`crate::service::ehr::folder_refs`). No openEHR spec governs this: our
//! own design.

use sea_query::Expr;

use super::Builder;
use super::expr::col;
use crate::aql::ir::Source;
use crate::db::iden::Node;

/// The alias of the head row of the object a reference names.
const HEAD: &str = "folder_ref_head";

/// The condition a referenced object's head row must meet for the reference
/// to be read.
#[derive(Debug, Clone)]
pub(super) struct FolderRefs(Expr);

impl Builder<'_> {
    /// The condition on the references a `FOLDER` of this query holds; `None`
    /// for a query that binds no `FOLDER`, or that withholds no object.
    pub(super) fn folder_refs(&self) -> Option<FolderRefs> {
        let folder =
            |source: &Source| matches!(source, Source::Rm(rm) if rm.rm_type.contains("FOLDER"));
        if !self.ir.sources.iter().any(folder) {
            return None;
        }
        self.gates
            .on_head(HEAD, None)
            .into_iter()
            .reduce(sea_query::ExprTrait::and)
            .map(FolderRefs)
    }
}

/// `data`, a fragment of the node row `alias`, without the `items` of a
/// `FOLDER`, for the cells that read none.
pub(super) fn without_items(alias: &str, data: &Expr) -> Expr {
    Expr::cust_with_exprs(
        "CASE WHEN $1 = 'FOLDER' THEN $2 - 'items' ELSE $3 END",
        [col(alias, Node::RmType), data.clone(), data.clone()],
    )
}

/// `data`, a fragment of the node row `alias` that holds its `items`, without
/// the references `refs` withholds when the row is a `FOLDER`. A folder left
/// with none reads as one that has no `items`.
pub(super) fn readable(alias: &str, data: &Expr, refs: &FolderRefs) -> Expr {
    // NOTE: our own design, the object is found among those of the folder's own EHR, by the uid
    // of the reference without its case and separators, so no spelling of an id is missed.
    Expr::cust_with_exprs(
        "CASE WHEN $1 = 'FOLDER' THEN \
         (SELECT (folder_data.v - 'items') || COALESCE( \
             (SELECT jsonb_build_object('items', jsonb_agg(folder_ref.item ORDER BY folder_ref.ord)) \
              FROM jsonb_array_elements(folder_data.v -> 'items') \
                   WITH ORDINALITY AS folder_ref(item, ord) \
              WHERE NOT EXISTS ( \
                  SELECT 1 FROM vo_head folder_ref_head \
                  WHERE folder_ref_head.ehr_id = $2 \
                    AND replace(folder_ref_head.vo_id::text, '-', '') = \
                        replace(lower(split_part(folder_ref.item #>> '{id,value}', '::', 1)), '-', '') \
                    AND ($3) IS NOT TRUE) \
              HAVING count(*) > 0), '{}'::jsonb) \
          FROM (SELECT $4 AS v) folder_data) \
         ELSE $5 END",
        [
            col(alias, Node::RmType),
            col(alias, Node::EhrId),
            refs.0.clone(),
            data.clone(),
            data.clone(),
        ],
    )
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The content of a whole object below the root of its version, as one value
//! that `DISTINCT` compares (QUERY master03 §DISTINCT, §COUNT).
//!
//! The specification does not say when two objects are the same value; what follows
//! is our own design. The value of an object is the whole of it, and a node row
//! holds its own members alone: what stands below it has rows of its own. So the
//! value is the fragment of each row under its path from the object: two objects
//! are equal wherever they stand and in whatever order their members were written,
//! a list goes by its order, and numbers are equal by value. The root of a version
//! needs none of this, since its `uid` tells it from every other.
//!
//! What is compared is the SHA-256 of that value ([`digest`]), 32 bytes for an object
//! of any size. Two objects that differ would be one value only where their digests
//! collide, and no collision of SHA-256 is known (FIPS 180-4).

use sea_query::{Expr, ExprTrait as _};

use crate::aql::ir::{LeafPath, Source};
use crate::db::iden::Node;

use super::Builder;
use super::expr::{col, fragment_source};
use super::folder_refs::FolderRefs;
use super::from::is_vo_root_type;

/// The alias of a node row of the object.
const ROW: &str = "content_n";

/// The content of the object at the node `num` of the rows `content_key` of
/// `vo_id`, `NULL` where there is none; `refs` withholds references of a
/// `FOLDER`.
///
/// The walk goes from a row to the rows it is the parent of, each found in the
/// interval of the subtree by the key of `node`; the `OFFSET 0` keeps that probe
/// one per row, whatever the planner takes the walk to be (PostgreSQL 18,
/// "Controlling the Planner with Explicit JOIN Clauses").
fn content(vo_id: Expr, content_key: Expr, num: Expr, refs: Option<&FolderRefs>) -> Expr {
    let fragment = fragment_source(ROW, None, None, refs);
    Expr::cust_with_exprs(
        format!(
            "(WITH RECURSIVE \"content_s\" (vo_id, sys_version, num, num_cap, place, body) AS ( \
                 SELECT content_n.vo_id, content_n.sys_version, content_n.num, content_n.num_cap, \
                        ''::text COLLATE \"C\", ($1)::text \
                 FROM node content_n \
                 WHERE content_n.tier = 'hot' AND content_n.vo_id = $2 \
                   AND content_n.sys_version = $3 AND content_n.num = $4 \
                 UNION ALL \
                 SELECT content_n.vo_id, content_n.sys_version, content_n.num, content_n.num_cap, \
                        content_s.place || content_n.path, ($5)::text \
                 FROM content_s, LATERAL ( \
                     SELECT below.* FROM node below \
                     WHERE below.tier = 'hot' AND below.vo_id = content_s.vo_id \
                       AND below.sys_version = content_s.sys_version \
                       AND below.num > content_s.num AND below.num <= content_s.num_cap \
                       AND below.parent_num = content_s.num OFFSET 0) content_n) \
              SELECT {} FROM content_s)",
            digest(&format!(
                "string_agg(to_jsonb(place)::text || ':' || {}, ',' ORDER BY place)",
                by_value("body")
            ))
        ),
        [fragment.clone(), vo_id, content_key, num, fragment],
    )
}

/// The SHA-256 of the text `value`.
fn digest(value: &str) -> String {
    format!("sha256(convert_to({value}, 'UTF8'))")
}

/// The text `body` of a `jsonb` value with each number in its shortest form, so two
/// texts are the same where the values are equal: `120.0` is `120`, and a string is
/// left as it is. `jsonb` writes the rest of a value in one way (PostgreSQL 18
/// §8.14).
fn by_value(body: &str) -> String {
    format!(
        "CASE WHEN {body} ~ '\\.[0-9]*0[],}}]' THEN regexp_replace({body}, \
         '(\"(?:[^\"\\\\]|\\\\.)*\")|(\\.[0-9]*[1-9])0+(?=[],}}])|\\.0+(?=[],}}])', \
         '\\1\\2', 'g') ELSE {body} END"
    )
}

/// What the read of a whole object answers for the expression that holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WholeRead {
    /// The fragment of its own node row.
    Fragment,
    /// That it is there, all a plain `COUNT` and an `EXISTS` ask: the row stands for
    /// its rebuilt fragment, which is never `NULL` (`crate::storage::slim`).
    Presence,
    /// All of it, which a `COUNT(DISTINCT …)` compares.
    Content,
}

impl Builder<'_> {
    /// Whether the whole object `leaf` names can stand below the root of its
    /// version: any but a versioned object no other holds. A `FOLDER` holds
    /// folders (RM common master05).
    pub(super) fn may_stand_below_a_root(&self, leaf: &LeafPath) -> bool {
        if !leaf.anchor.is_empty() {
            return true;
        }
        match self.ir.sources.get(leaf.source.0) {
            Some(Source::Rm(source)) => {
                source.rm_type.is_empty()
                    || source
                        .rm_type
                        .names()
                        .iter()
                        .any(|name| name == "FOLDER" || !is_vo_root_type(name))
            }
            Some(Source::Ehr(_)) => false,
            Some(Source::Version(_)) | None => true,
        }
    }

    /// The value `leaf` reads off the node row `at`: `own`, the read of that row, or
    /// all of the object where a `COUNT(DISTINCT …)` compares a whole one.
    pub(super) fn compared(&self, leaf: &LeafPath, at: &str, own: Expr) -> Expr {
        if self.whole_read == WholeRead::Content
            && leaf.is_whole_object()
            && self.may_stand_below_a_root(leaf)
        {
            return self.counted_content(at, own);
        }
        own
    }

    /// The value of the whole object at the node row `at` for a
    /// `COUNT(DISTINCT …)`: that of `own`, its own fragment, for a root, which carries
    /// its `uid`, and for a row with nothing below it.
    fn counted_content(&self, at: &str, own: Expr) -> Expr {
        let num = || col(at, Node::Num);
        let own = Expr::cust_with_exprs(
            format!(
                "(SELECT {} FROM (SELECT ($1)::text AS body OFFSET 0) content_o)",
                digest(&by_value("body"))
            ),
            [own],
        );
        let compared: Expr = sea_query::CaseStatement::new()
            .case(num().eq(0).or(num().eq(col(at, Node::NumCap))), own)
            .finally(content(
                col(at, Node::VoId),
                col(at, Node::SysVersion),
                num(),
                self.folder_refs().as_ref(),
            ))
            .into();
        // An aggregate gathers its items as `jsonb` (`select::aggregate_over_items`).
        Expr::cust_with_exprs("to_jsonb(encode($1, 'base64'))", [compared])
    }

    /// The value of the whole object the locator columns `vo_id`, `sys_version`
    /// and `num` name: the version of a root, and otherwise its content, whose
    /// rows the content key of the version names.
    pub(super) fn located_content(&self, [vo_id, sys_version, num]: [Expr; 3]) -> Expr {
        let content_key = Expr::cust_with_exprs(
            "(SELECT content_v.content_key FROM version content_v \
              WHERE content_v.tier = 'hot' AND content_v.vo_id = $1 \
                AND content_v.sys_version = $2)",
            [vo_id.clone(), sys_version.clone()],
        );
        let root = Expr::cust_with_exprs(
            "uuid_send($1) || int4send($2)",
            [vo_id.clone(), sys_version],
        );
        let at_root = num.clone().eq(0).and(vo_id.clone().is_not_null());
        sea_query::CaseStatement::new()
            .case(at_root, root)
            .finally(content(
                vo_id,
                content_key,
                num,
                self.folder_refs().as_ref(),
            ))
            .into()
    }
}

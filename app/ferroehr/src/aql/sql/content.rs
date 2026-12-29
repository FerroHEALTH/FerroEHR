// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The content of a whole object below the root of its version, as one value
//! that `DISTINCT` compares (QUERY master03 §DISTINCT, §COUNT).
//!
//! The specification does not say when two objects are the same value; what follows
//! is our own design. The value of an object is the whole of it, and a node row
//! holds its own members alone: what stands below it has rows of its own. So the
//! value is each row under its path from the object: two objects
//! are equal wherever they stand and in whatever order their members were written,
//! a list goes by its order, and numbers are equal by value. A body kept as it was sent,
//! which a member its client signed and a draft are, is compared as it was sent: the
//! same object without a `_type` its slot implies is another value. The root of a version
//! needs none of this, since its `uid` tells it from every other.
//!
//! What is compared is the SHA-256 of that value (`digest!`), 32 bytes for an object
//! of any size. Two objects that differ would be one value only where their digests
//! collide, and no collision of SHA-256 is known (FIPS 180-4).

use sea_query::{Expr, ExprTrait as _};

use crate::aql::ir::{LeafPath, Source};
use crate::db::iden::Node;

use super::Builder;
use super::expr::{call, col, resolved_data};
use super::folder_refs::{FolderRefs, readable};
use super::from::is_vo_root_type;

/// The alias of a node row of the object.
const ROW: &str = "content_n";

/// The SHA-256 of a text.
macro_rules! digest {
    ($value:expr) => {
        concat!("sha256(convert_to(", $value, ", 'UTF8'))")
    };
}

/// The text of a `jsonb` value with each number in its shortest form, so two
/// texts are the same where the values are equal: `120.0` is `120`, and a string is
/// left as it is. `jsonb` writes the rest of a value in one way (PostgreSQL 18
/// §8.14).
macro_rules! by_value {
    ($body:literal) => {
        concat!(
            "CASE WHEN ",
            $body,
            " LIKE '%.%' AND ",
            $body,
            " ~ '\\.[0-9]*0[],}]' THEN regexp_replace(",
            $body,
            ", '(\"(?:[^\"\\\\]|\\\\.)*\")|(\\.[0-9]*[1-9])0+(?=[],}])|\\.0+(?=[],}])', \
             '\\1\\2', 'g') ELSE ",
            $body,
            " END"
        )
    };
}

/// The value of the object over the nodes `$5` to `$6` of the rows `$4` of `$3`, whose
/// fragments are `$1` and whose other columns are `$2`.
const CONTENT: &str = concat!(
    "(WITH RECURSIVE \"content_o\" AS MATERIALIZED ( \
         SELECT content_n.num, content_n.parent_num, content_n.path, \
                COALESCE($1, '{}'::jsonb)::text AS data, \
                $2::text AS held \
         FROM node content_n \
         WHERE content_n.tier = 'hot' AND content_n.vo_id = $3 \
           AND content_n.sys_version = $4 AND content_n.num >= $5 \
           AND content_n.num <= $6), \
     \"content_s\" (num, place, data, held) AS ( \
         SELECT num, ''::text COLLATE \"C\", data, held \
         FROM content_o WHERE num = $7 \
         UNION ALL \
         SELECT below.num, content_s.place || below.path, below.data, below.held \
         FROM content_s JOIN content_o below \
           ON below.parent_num = content_s.num AND below.num > content_s.num) \
      SELECT ",
    digest!(concat!(
        "string_agg(ROW(place, ",
        by_value!("data"),
        ", held)::text, ',' ORDER BY place)"
    )),
    " FROM content_s)"
);

/// The value of the fragment `$1`.
const FRAGMENT: &str = concat!(
    "(SELECT ",
    digest!(by_value!("body")),
    " FROM (SELECT ($1)::text AS body OFFSET 0) content_o)"
);

/// The content of the object over the nodes `num` to `num_cap` of the rows
/// `content_key` of `vo_id`, `NULL` where there is none; `refs` withholds references of a
/// `FOLDER`.
///
/// A row is compared as it is stored: which members its columns hold follows from the
/// members it has and never from their order (`crate::storage::slim`). Those it shares
/// with an earlier row are put back, its numbers brought to one form, and nothing is
/// rebuilt. The rows
/// of the object are one range of the key of `node`, read once, and the walk that
/// gives each its path from the object goes over them in memory.
fn content(
    vo_id: Expr,
    content_key: Expr,
    [num, num_cap]: [Expr; 2],
    refs: Option<&FolderRefs>,
) -> Expr {
    let data = resolved_data(ROW);
    let data = refs.map_or(data.clone(), |refs| readable(ROW, &data, refs));
    Expr::cust_with_exprs(
        CONTENT,
        [data, held(), vo_id, content_key, num.clone(), num_cap, num],
    )
}

/// The columns of [`ROW`] that hold a part of its fragment, as one row value: what
/// `ext.node_fragment` puts back below the root of a version, its number by value.
fn held() -> Expr {
    let mut columns: Vec<Expr> = [
        Node::RmType,
        Node::Archetype,
        Node::Name,
        Node::NameCode,
        Node::NameTerminology,
        Node::ValueType,
        Node::ValueText,
        Node::ValueCode,
        Node::ValueTerminology,
        Node::RmVersion,
        Node::Language,
        Node::Encoding,
        Node::OriginCompact,
        Node::TimeCompact,
        Node::PartySelf,
    ]
    .into_iter()
    .map(|column| col(ROW, column))
    .collect();
    columns.push(call("trim_scale", vec![col(ROW, Node::ValueNum)]));
    call("ROW", columns)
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
        let own = Expr::cust_with_exprs(FRAGMENT, [own]);
        let compared: Expr = sea_query::CaseStatement::new()
            .case(num().eq(0).or(num().eq(col(at, Node::NumCap))), own)
            .finally(content(
                col(at, Node::VoId),
                col(at, Node::SysVersion),
                [num(), col(at, Node::NumCap)],
                self.folder_refs().as_ref(),
            ))
            .into();
        // An aggregate gathers its items as `jsonb` (`select::aggregate_over_items`).
        Expr::cust_with_exprs("to_jsonb(encode($1, 'base64'))", [compared])
    }

    /// The value of the whole object the locator columns `vo_id`, `sys_version`,
    /// `num` and `num_cap` name: the version of a root, and otherwise its content, whose
    /// rows the content key of the version names.
    pub(super) fn located_content(&self, [vo_id, sys_version, num, num_cap]: [Expr; 4]) -> Expr {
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
                [num, num_cap],
                self.folder_refs().as_ref(),
            ))
            .into()
    }
}

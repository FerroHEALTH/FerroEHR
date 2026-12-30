// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The version, head and node CTEs every folded commit statement carries.
//! No openEHR spec governs the SQL: our own design.

use super::FoldedVersion;
use crate::storage::sql_text::{SqlText, Token};
use crate::storage::version_repo::head_upsert::{HeadEpisodes, HeadUpsert, Placement};
use crate::storage::withdrawal_note;

/// The columns a version insert names, in the order every folded statement
/// binds them.
const VERSION_COLUMNS: &str = "vo_id, kind, ehr_id, sys_version, trunk_version, branch_number, \
     branch_version, lifecycle_state, creating_system_id, preceding_version_uid, contribution_id, \
     commit_audit_id, template_id, signature, signature_client_supplied, stable_compatible, body, \
     origins, committed_at, other_input_version_uids, content_digest, content_sys_version, \
     lifecycle_state_text, lifecycle_state_stated";

/// Writes to `sql` the version-row, head-upsert and node CTEs of one
/// version, named `v`, `h` and `n` with the index `suffix`: the version's
/// twenty-one parameters start at `first` in the order [`super::bind_version`] binds
/// them, its node arrays at `nodes`, its episodes at `episodes` when its
/// `placement` writes them ([`super::bind_episodes`]), and `[ehr, contribution,
/// audit, from]` name the owning EHR, the CONTRIBUTION and audit ids and the
/// CTEs the version row is selected from. A `created` version, the first of
/// its object, takes the head insert alone.
pub(in crate::storage::version_repo) fn version_ctes(
    sql: &mut SqlText,
    suffix: Option<usize>,
    [ehr, contribution, audit, from]: [Token; 4],
    first: usize,
    (nodes, placement, episodes, created): (usize, Placement, usize, bool),
) {
    let p = |offset: usize| Token::Param(first + offset);
    let list = |sql: &mut SqlText, offsets: &[usize]| {
        for (i, offset) in offsets.iter().enumerate() {
            if i > 0 {
                sql.push(", ");
            }
            sql.param(first + offset);
        }
    };
    let version = Token::Named("v", suffix, "");
    let named = |sql: &mut SqlText, stem: &'static str| {
        sql.token(Token::Named(stem, suffix, ""));
    };
    let head = HeadUpsert {
        vo: p(0),
        kind: p(1),
        ehr,
        ordinal: p(2),
        lifecycle: p(6),
        template: p(9),
        archetype: p(19),
        episodes: match placement {
            Placement::Untouched => HeadEpisodes::Untouched,
            Placement::Cleared => HeadEpisodes::Cleared,
            Placement::Placed => HeadEpisodes::Placed(episodes),
        },
        committed_at: p(14),
        version,
    };
    sql.push(", ")
        .token(version)
        .push(" AS ( INSERT INTO version (")
        .push(VERSION_COLUMNS)
        .push(") SELECT ");
    list(sql, &[0, 1]);
    sql.push(", ").token(ehr).push(", ");
    list(sql, &[2, 3, 4, 5, 6, 7, 8]);
    sql.push(", ")
        .token(contribution)
        .push(", ")
        .token(audit)
        .push(", ");
    list(sql, &[9, 10, 11, 12, 13, 15]);
    sql.push(", ").token(p(14)).push("::timestamptz, ");
    list(sql, &[16, 17, 18]);
    sql.push(", (")
        .token(p(20))
        .push("::text[])[1], (")
        .token(p(20))
        .push("::text[])[2]::jsonb");
    sql.push(" FROM ")
        .token(from)
        .push(" RETURNING content_key ), ");
    named(sql, "h");
    sql.push(" AS ( ");
    if created {
        head.insert(sql, "= 1");
    } else {
        head.advance(sql);
        sql.push(" ), ");
        named(sql, "hc");
        sql.push(" AS ( ");
        head.insert(sql, "= 1");
    }
    sql.push(" ), ");
    named(sql, "n");
    sql.push(" AS ( ");
    crate::storage::node_write::node_insert_cte(sql, [p(0), p(2), ehr], version, nodes);
    sql.push(" )");
}

/// The texts of `version`: the second of `texts` when it leaves a note for the
/// journal of withdrawals ([`withdrawal_note::cte`]), else the first.
pub(super) fn noted<T>(
    [plain, noting]: &'static [T; 2],
    version: &FoldedVersion<'_>,
) -> &'static T {
    if withdrawal_note::withdraws(version.ehr_id, version.sys_version, version.keeps_access) {
        noting
    } else {
        plain
    }
}

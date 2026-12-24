// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The head-row upsert every folded commit statement carries, and what it
//! does with the head row's episodes (#6413). No openEHR spec governs storage:
//! our own design.

use super::commit::FoldedVersion;
use crate::storage::sql_text::{SqlText, Token};
use crate::versioning::latest::TRUNK_KINDS;

/// What a version's head upsert does with the head row's `episodes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeadEpisodes {
    /// Leaves them as they are: a first version placed in none, or a version
    /// of a kind no episode places.
    Untouched,
    /// Clears them on a trunk commit: a later COMPOSITION version placed in
    /// none, which moves the object out of its episodes.
    Cleared,
    /// Writes the parameter of this number on a trunk commit.
    Placed(usize),
}

/// What a version does with its object's episodes, the three statement
/// variants a shape is built in ([`HeadEpisodes`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Placement {
    /// [`HeadEpisodes::Untouched`].
    Untouched = 0,
    /// [`HeadEpisodes::Cleared`].
    Cleared = 1,
    /// [`HeadEpisodes::Placed`].
    Placed = 2,
}

impl Placement {
    /// Every variant, in the order of its discriminant.
    pub(crate) const ALL: [Self; 3] = [Self::Untouched, Self::Cleared, Self::Placed];

    /// What `v` does with its object's episodes.
    pub(crate) fn of(v: &FoldedVersion<'_>) -> Self {
        if !v.episodes.is_empty() {
            Self::Placed
        } else if v.kind == "COMPOSITION" && v.preceding_version_uid.is_some() {
            Self::Cleared
        } else {
            Self::Untouched
        }
    }

    /// The statement text among the three of `texts` this variant runs.
    pub(crate) fn pick(self, texts: &[String; 3]) -> &str {
        match self {
            Self::Untouched => &texts[0],
            Self::Cleared => &texts[1],
            Self::Placed => &texts[2],
        }
    }
}

/// The head upsert both folded commit statements carry.
///
/// A commit that becomes the head ([`Self::becomes_head`]) advances every column;
/// any other, on a branch, advances only the any-lineage head ordinal and the
/// commit instant. A
/// create inserts the row ([`Self::insert`]); every later version updates it
/// ([`Self::advance`]). The update applies only when the committing ordinal
/// is greater than the recorded one, so a replayed statement never walks the
/// head backwards.
///
/// The branch, ordinal, lifecycle, template, archetype and the episodes of
/// [`HeadEpisodes::Placed`] are the caller's parameter placeholders; `FROM`
/// the version CTE orders each CTE after the version insert.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeadUpsert {
    /// The versioned object's id.
    pub(crate) vo: Token,
    /// The versioned object's RM type.
    pub(crate) kind: Token,
    /// The owning EHR, `NULL` for a party.
    pub(crate) ehr: Token,
    /// The new version's `sys_version`.
    pub(crate) ordinal: Token,
    /// The new version's `branch_number`; `0` is a trunk commit.
    pub(crate) branch: Token,
    /// The new version's `lifecycle_state`.
    pub(crate) lifecycle: Token,
    /// The template the new version was validated against.
    pub(crate) template: Token,
    /// The root archetype of the new version's content.
    pub(crate) archetype: Token,
    /// What the upsert does with the head row's episodes.
    pub(crate) episodes: HeadEpisodes,
    /// The commit instant.
    pub(crate) committed_at: Token,
    /// The CTE that inserted the version row, which orders this one after it.
    pub(crate) version: Token,
}

impl HeadUpsert {
    /// Writes to `sql` whether the version becomes the one the head row names:
    /// it is on the trunk, or the head of its kind is the latest version
    /// ([`TRUNK_KINDS`]).
    fn becomes_head(&self, sql: &mut SqlText) {
        sql.push("(")
            .token(self.branch)
            .push(" = 0 OR ")
            .token(self.kind);
        for (at, kind) in TRUNK_KINDS.iter().enumerate() {
            sql.push(if at == 0 { " NOT IN ('" } else { "', '" })
                .push(kind);
        }
        sql.push("'))");
    }

    /// Writes to `sql` the monotonic upsert of a later version's head row,
    /// which writes a row for an ordinal above 1 alone.
    pub(crate) fn advance(&self, sql: &mut SqlText) {
        let branch = self.branch;
        self.insert(sql, "> 1");
        sql.push(
            " ON CONFLICT (vo_id) DO UPDATE SET \
             head_sys_version = EXCLUDED.head_sys_version, \
             committed_at = EXCLUDED.committed_at, \
             trunk_head_sys_version = CASE WHEN ",
        );
        self.becomes_head(sql);
        sql.push(
            " THEN EXCLUDED.head_sys_version ELSE vo_head.trunk_head_sys_version END, \
             trunk_head_content_key = CASE WHEN ",
        );
        self.becomes_head(sql);
        sql.push(
            " THEN EXCLUDED.trunk_head_content_key ELSE vo_head.trunk_head_content_key END, \
             lifecycle_state = CASE WHEN ",
        );
        self.becomes_head(sql);
        sql.push(
            " THEN EXCLUDED.lifecycle_state ELSE vo_head.lifecycle_state END, \
             template_id = CASE WHEN ",
        );
        self.becomes_head(sql);
        sql.push(
            " THEN EXCLUDED.template_id ELSE vo_head.template_id END, \
             root_archetype = CASE WHEN ",
        );
        self.becomes_head(sql);
        sql.push(" THEN EXCLUDED.root_archetype ELSE vo_head.root_archetype END");
        match self.episodes {
            HeadEpisodes::Untouched => {}
            HeadEpisodes::Cleared | HeadEpisodes::Placed(_) => {
                sql.push(", episodes = CASE WHEN ")
                    .token(branch)
                    .push(" = 0 THEN EXCLUDED.episodes ELSE vo_head.episodes END");
            }
        }
        sql.push(" WHERE EXCLUDED.head_sys_version > vo_head.head_sys_version AND (")
            .token(branch)
            .push(
                " <> 0 OR vo_head.trunk_head_sys_version IS NULL \
                 OR EXCLUDED.head_sys_version > vo_head.trunk_head_sys_version)",
            );
    }

    /// Writes to `sql` the head row's insert, which writes a row for an
    /// ordinal `ordinals` admits (`= 1`, a create).
    pub(crate) fn insert(&self, sql: &mut SqlText, ordinals: &'static str) {
        let Self {
            vo,
            kind,
            ehr,
            ordinal,
            branch: _,
            lifecycle,
            template,
            archetype,
            episodes,
            committed_at,
            version,
        } = *self;
        sql.push(
            "INSERT INTO vo_head (vo_id, kind, ehr_id, head_sys_version, \
             trunk_head_sys_version, trunk_head_content_key, lifecycle_state, template_id, \
             root_archetype",
        );
        if let HeadEpisodes::Placed(_) = episodes {
            sql.push(", episodes");
        }
        sql.push(", committed_at) SELECT ")
            .token(vo)
            .push(", ")
            .token(kind)
            .push(", ")
            .token(ehr)
            .push(", ")
            .token(ordinal)
            .push(", CASE WHEN ");
        self.becomes_head(sql);
        sql.push(" THEN ")
            .token(ordinal)
            .push(" ELSE NULL END, CASE WHEN ");
        self.becomes_head(sql);
        sql.push(" THEN ")
            .token(version)
            .push(".content_key ELSE NULL END, ")
            .token(lifecycle)
            .push(", ")
            .token(template)
            .push(", ")
            .token(archetype);
        if let HeadEpisodes::Placed(at) = episodes {
            sql.push(", ").param(at).push("::bytea[]");
        }
        sql.push(", ")
            .token(committed_at)
            .push("::timestamptz FROM ")
            .token(version)
            .push(" WHERE ")
            .token(ordinal)
            .push("::int ")
            .push(ordinals);
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Greenfield decomposed node storage.
//!
//! The codec between canonical openEHR JSON and the stored `node` rows, plus the
//! row I/O for the versioned-object spine
//! (`version`/`audit`/`contribution`/`vo_attestation`).
//!
//! No openEHR spec governs the physical storage; this is our own PG19-native
//! design, grounded on docs-verified `PostgreSQL` physics (no partial jsonb
//! detoast, GIN serves no ordering). The change-control law the row I/O upholds
//! is RM common master06; the identifier forms preserved verbatim in each
//! fragment are BASE `base_types` master05 and `foundation_types`
//! master03/05/06.
//!
//! One file per concern; consumers import each item from its defining submodule
//! (no re-exports):
//! - [`render::decompose`] / [`codec::reassemble`] — the pure content transform.
//! - [`render::nodes::StoredNode`] / [`row::ReadRow`] / [`row::NodeContent`] —
//!   the write and lean read row shapes.
//! - [`structure::is_structure_type`] / [`structure::is_versioned_root_type`] /
//!   [`structure::archetype_parts`] — the decomposition granularity, delegated
//!   to the BMM-generated RM model plus the demographic delta (the party roots
//!   and the containers nested in them).
//! - [`error::StorageError`] plus the crate-internal `error::classify_sqlx` —
//!   the error surface and the SQLSTATE to status bridge.
//! - [`promoted::PROMOTED_LEAVES`] — the `(rm_type, path)` to node-column
//!   mapping the write codec and the AQL read lowering both consult, so a hot
//!   leaf reads an indexed column.
//! - [`slim`] — what a `node` row stores of its fragment once its
//!   columns hold the rest, and the typed `ELEMENT` value columns.
//! - [`header`] — the archetype header, language and encoding a node below
//!   the root keeps in columns.
//! - [`node_repo`] — `node`-table writes and the node-to-canonical reloads.
//! - [`blob_ref`] — the multimedia blob reference index the node write path
//!   maintains and the blob collector reads.
//! - [`version_repo`] — the versioned-object spine (row I/O, folder-membership
//!   and event-outbox writes, the [`version_repo::read::StoredVersion`] read
//!   shape), itself one file per concern.
//! - [`ehr_repo`] — `ehr`-table and `ehr_folder`-membership reads and writes.
//! - [`extract_repo`] — the reads behind an EHR Extract.
//! - [`tag_repo`] — the `item_tag` store (EHR-scoped and demographic).
//! - [`marks`] — the restriction register, the research objection and the
//!   retention register, and the marks on `ehr` / `vo_head` they drive.
//! - [`access_projection`] — the `EHR_ACCESS` settings, directives and labels
//!   each EHR's current version projects.
//! - [`access_delay`] — the EHDS Art. 3(3) delay of the person's own access
//!   and its mark on `vo_head`.
//! - [`policy_register`] — the versions of the operational-policy admin
//!   registers.
//! - [`access_policy`] — the versions of the controller's
//!   `VERSIONED_ACCESS_POLICY`.
//! - [`integrity`] — the reads of the storage-integrity sweep and the node rebuild.
//! - [`template_repo`] — the OPT 1.4 `template_store` and the `template_ref`
//!   registry of every template address a version may name.
//! - [`archetype_repo`] — the ADL 1.4 `archetype_store`.
//! - [`adl2_repo`] — the ADL2 `adl2_artefact` store and its specialisation
//!   edges.
//! - [`stored_query_repo`] — the registered queries of `stored_query`.
//! - [`dump_repo`] — the rows the admin dump writes to an archive and the load
//!   writes back.
//! - [`dpop_replay`] — the `DPoP` proof replay store every replica shares.
//! - [`erasure`] — the physical erasure of an EHR or a party: what the cascade
//!   leaves behind, what it reads first, and the erasure tombstone.
//!
//! The seam with the versioning layer is a value contract rather than shared
//! SQL: versioning owns the semantics (classify, tree placement, lifecycle,
//! sign, attest, import policy) and calls these functions with plain inputs,
//! consuming [`version_repo::read::StoredVersion`] on read.

/// The select-list item that reads, as `access_revision`, the revision of
/// the settings row of the EHR the SQL expression `$ehr` names
/// ([`access_projection::Revision`]), in a scalar subquery over the view
/// `access_revision_of`, which the planner merges into the statement, so the
/// read runs no statement of its own (#5888). Each domain's schema defines
/// the view, so a statement both domains run reads it: the clinical one reads
/// the row, the party one has none and reads `NULL` (migrations
/// `clinical/0051` and `party/0053`). Beside it, the policy and definition
/// revisions from the view `request_revisions` at the same snapshot, which a
/// request that confirms its policy copies after it ran checks them against
/// (`policy_register::observed`, #6251).
macro_rules! access_revision {
    ($ehr:literal) => {
        concat!(
            "(SELECT ar.revision FROM access_revision_of ar WHERE ar.ehr_id = ",
            $ehr,
            ") AS access_revision, ",
            "(SELECT rr.policy FROM request_revisions rr) AS policy_revision, ",
            "(SELECT rr.definitions FROM request_revisions rr) AS definition_revision"
        )
    };
}

/// The select-list item that reads, as `party_revisions`, the transaction of
/// the newest grant stamp (`party/0016`), whether a caller facts stamp exists
/// that the snapshot bound at the placeholder `$held` did not see, and the
/// transaction of the newest binding stamp (`party/0013`), through
/// `party_door.party_revisions(held)`, the one function of the party domain
/// the clinical roles may run, where the two domains share a database
/// (`party/0009`). One record, so a column of another type joins it as one
/// more field. Only a ride that has not read them yet selects it
/// (`party_binding::request::reads_door`, #6320), binding
/// `party_binding::request::door` (#6074).
macro_rules! party_revisions {
    ($held:literal) => {
        concat!(
            "(SELECT ROW(pr.grants, pr.facts_behind, pr.bindings) ",
            "FROM party_door.party_revisions(",
            $held,
            "::pg_snapshot) pr) AS party_revisions, "
        )
    };
}

/// [`party_revisions!`] for a statement the party pool runs, which reads the
/// party store's revisions from their own table, with no door call (#6320).
macro_rules! party_revisions_here {
    ($held:literal) => {
        concat!(
            "(SELECT ROW(party.binding_grant_newest(), party.facts_behind(",
            $held,
            "::pg_snapshot), party.binding_newest())) AS party_revisions, "
        )
    };
}

/// The select-list item that reads, as `policy_revisions`, the policy and
/// definition revisions through `clinical_door.policy_revisions`, the one
/// relation of the clinical domain the party roles may read, where the two
/// domains share a database (`clinical/0009`). One record, so a column of
/// another type joins it as one more field. Only a party statement of a
/// request that confirms its policy copies after it ran selects it
/// (`policy_register::observed::reads_clinical_door`, #6320).
macro_rules! policy_revisions {
    () => {
        "(SELECT ROW(cr.policy, cr.definitions) FROM clinical_door.policy_revisions cr) \
         AS policy_revisions, "
    };
}

/// The columns of [`access_facts::HeadFacts`], read off the `vo_head` row
/// aliased `h`: what the access evaluator judges an object by; `episodes`
/// adds the head's episodes ([`crate::access_eval::episodes`]).
macro_rules! head_facts {
    () => {
        concat!(head_object_facts!(), access_revision!("h.ehr_id"))
    };
    (episodes) => {
        concat!(head_episodes!(), head_facts!())
    };
}

/// The select-list item that reads the episodes the object of the `vo_head` row
/// aliased `h` is judged by, for a read that selects them
/// ([`crate::access_eval::episodes`]).
macro_rules! head_episodes {
    () => {
        concat!(
            or_last_stated!("h.episodes", stated_episodes!()),
            " AS access_episodes, "
        )
    };
}

/// `$held`, a column of the `vo_head` row aliased `h`, or for a logically deleted
/// object, whose head holds none, `$stated` of the last version `c` with content,
/// which is what the object is judged by (RM common master06 §Logical Deletion).
macro_rules! or_last_stated {
    ($held:literal, $stated:expr) => {
        concat!(
            "CASE WHEN h.lifecycle_state = '523' THEN (SELECT ",
            $stated,
            " FROM version c WHERE c.tier = h.tier AND c.vo_id = h.vo_id ",
            "AND c.body IS NOT NULL ORDER BY c.sys_version DESC LIMIT 1) ELSE ",
            $held,
            " END"
        )
    };
}

/// The `archetype_node_id` of the root node of the version aliased `c`.
macro_rules! stated_archetype {
    () => {
        concat!(
            "(SELECT COALESCE(n.data->>'archetype_node_id', ",
            "ext.node_archetype_node_id(n.archetype, n.rm_version)) FROM node n ",
            "WHERE n.tier = c.tier AND n.vo_id = c.vo_id AND n.sys_version = c.content_key ",
            "AND n.num = 0)"
        )
    };
}

/// The template of the version aliased `c`, or for one that states none, as a draft
/// may (RM common master06 §Incomplete Content), the last one stated before it.
macro_rules! stated_template {
    () => {
        "COALESCE(c.template_id, (SELECT p.template_id FROM version p WHERE p.tier = c.tier \
         AND p.vo_id = c.vo_id AND p.sys_version < c.sys_version AND p.template_id IS NOT NULL \
         ORDER BY p.sys_version DESC LIMIT 1))"
    };
}

/// The episodes of care the content of the version aliased `c` names, as the head row
/// keeps those of the latest version ([`crate::versioning::episode::stored`]), `NULL`
/// when it names none.
///
/// The commit writes them to the head row alone, so those of another version are read
/// off its `ELEMENT` rows below `other_context`, each `DV_IDENTIFIER` as
/// [`crate::versioning::episode::EpisodeKey`] digests it.
macro_rules! stated_episodes {
    () => {
        "NULLIF(ARRAY(SELECT DISTINCT sha256(convert_to(n.data #>> '{value,issuer}', 'UTF8') \
         || decode('00', 'hex') || convert_to(n.data #>> '{value,id}', 'UTF8')) \
         FROM node n WHERE n.tier = c.tier AND n.vo_id = c.vo_id \
         AND n.sys_version = c.content_key AND n.rm_type = 'ELEMENT' \
         AND n.name_code = 'episode' AND n.name_terminology = 'openehr_access' \
         AND n.data #>> '{value,_type}' = 'DV_IDENTIFIER' \
         AND btrim(n.data #>> '{value,issuer}') <> '' AND btrim(n.data #>> '{value,id}') <> '' \
         AND EXISTS (SELECT 1 FROM node o WHERE o.tier = n.tier AND o.vo_id = n.vo_id \
         AND o.sys_version = n.sys_version AND o.path = 'other_context.' \
         AND n.num BETWEEN o.num AND o.num_cap) ORDER BY 1), '{}'::bytea[])"
    };
}

/// The join of the rows a member `m`, a version named by `vo_id` and `sys_version`,
/// is judged by, as head rows aliased `h`: the head of its object, and what the
/// version itself states, or the last content before it, where the head names
/// another version. A member is served when each of its rows is admitted.
macro_rules! judged_heads {
    () => {
        concat!(
            "JOIN LATERAL (SELECT k.vo_id, k.ehr_id, k.tier, k.lifecycle_state, ",
            "k.template_id, k.root_archetype, k.committed_at, k.episodes, k.person_withheld_until, ",
            "k.trunk_head_sys_version FROM vo_head k WHERE k.vo_id = m.vo_id ",
            "UNION ALL SELECT k.vo_id, k.ehr_id, k.tier, '532', ",
            stated_template!(),
            ", ",
            stated_archetype!(),
            ", c.committed_at, ",
            stated_episodes!(),
            ", k.person_withheld_until, c.sys_version ",
            "FROM vo_head k JOIN LATERAL (SELECT c.tier, c.vo_id, c.sys_version, ",
            "c.content_key, c.template_id, c.committed_at FROM version c WHERE c.tier = k.tier ",
            "AND c.vo_id = k.vo_id AND c.sys_version <= m.sys_version AND c.body IS NOT NULL ",
            "ORDER BY c.sys_version DESC LIMIT 1) c ON true WHERE k.vo_id = m.vo_id ",
            "AND c.sys_version <> k.trunk_head_sys_version) h ON true "
        )
    };
}

/// The commit time, the template and the root archetype the object of the `vo_head`
/// row aliased `h` is judged by.
macro_rules! head_content {
    () => {
        concat!(
            or_last_stated!("h.committed_at", "c.committed_at"),
            " AS access_recorded, ",
            or_last_stated!("h.template_id", stated_template!()),
            " AS access_template, ",
            or_last_stated!("h.root_archetype", stated_archetype!()),
            " AS access_archetype, "
        )
    };
}

/// The columns `ehr_repo::RecordNotices` is read from, of the `ehr` row aliased
/// `e`.
macro_rules! record_notices {
    () => {
        concat!(
            "e.archived_at, e.undone_merges, ",
            "(SELECT min(q.since) FROM record_doubt q WHERE q.value = lower(e.subject_id) \
              AND q.namespace = e.subject_namespace AND q.standing IN ('own', 'kept', 'closed', 'nobody')) AS in_doubt_since, "
        )
    };
}

/// [`head_facts`] but the settings revision, for a statement that selects the
/// revision beside them once (#5773).
macro_rules! head_object_facts {
    () => {
        concat!(
            "h.ehr_id AS access_ehr_id, ",
            head_content!(),
            or_last_stated!(
                "(SELECT t.origins FROM version t WHERE t.tier = h.tier AND t.vo_id = h.vo_id \
                 AND t.sys_version = h.trunk_head_sys_version)",
                "c.origins"
            ),
            " AS access_origins, "
        )
    };
}

/// The condition that the version row aliased `$alias` was committed at or
/// before the instant bound at the placeholder `$at`, for every statement that
/// reads a version at an instant.
///
/// Its first half holds for every row and is there for the planner: it is the
/// predicate of `idx_version_hot_at_time` (migrations `clinical/0028` and
/// `party/0030`), which `PostgreSQL` uses only for a statement that states it. A
/// read of the latest version does not and keeps to its key, where the index
/// would walk every version of the object. No openEHR spec governs indexes: our
/// own design.
macro_rules! at_or_before {
    ($alias:literal, $at:literal) => {
        concat!(
            "isfinite(",
            $alias,
            ".committed_at) AND ",
            $alias,
            ".committed_at <= ",
            $at,
            "::timestamptz"
        )
    };
}

pub(crate) use {stated_archetype, stated_episodes, stated_template};

pub mod access_care;
pub mod access_delay;
pub mod access_facts;
pub mod access_policy;
pub mod access_projection;
pub mod adl2_repo;
pub mod archetype_repo;
pub mod blob_ref;
pub mod codec;
pub mod cohort_predicate;
pub mod compact;
pub mod ddl_template;
pub mod dpop_replay;
pub mod dump_repo;
pub mod ehr_repo;
pub mod erasure;
pub mod error;
pub mod extract_repo;
pub mod gzip;
pub mod header;
pub mod instance_repo;
pub mod integrity;
pub mod left_behind;
pub mod marked_after_move;
pub mod marks;
pub mod moved_back;
pub mod moved_documents;
pub mod node_repo;
pub mod node_write;
pub mod party_heads;
pub mod party_reverse;
pub mod party_source;
pub mod policy_register;
pub mod promoted;
pub mod record_doubt;
pub mod render;
pub mod row;
pub mod shared;
pub mod slim;
pub(crate) mod sql_text;
pub mod stored_query_repo;
pub mod stored_text;
pub mod structure;
pub mod subject_ehrs;
pub mod subject_persons;
pub mod tag_repo;
pub mod template_repo;
pub mod undone_merge;
pub mod version_notice;
pub mod version_repo;
pub(crate) mod withdrawal_note;

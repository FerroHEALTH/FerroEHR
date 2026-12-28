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
/// definition revisions through `clinical_door.policy_revisions()`, the one
/// function of the clinical domain the party roles may run, where the two
/// domains share a database (`clinical/0009`). One record, so a column of
/// another type joins it as one more field. Only a party statement of a
/// request that confirms its policy copies after it ran selects it
/// (`policy_register::observed::reads_clinical_door`, #6320).
macro_rules! policy_revisions {
    () => {
        "(SELECT ROW(cr.policy, cr.definitions) FROM clinical_door.policy_revisions() cr) \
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

/// The select-list item that reads the episodes of the `vo_head` row aliased
/// `h`, for a read that selects them ([`crate::access_eval::episodes`]).
macro_rules! head_episodes {
    () => {
        "h.episodes AS access_episodes, "
    };
}

/// The columns `ehr_repo::RecordNotices` is read from, of the `ehr` row aliased
/// `e`.
macro_rules! record_notices {
    () => {
        "e.archived_at, e.undone_merges, "
    };
}

/// [`head_facts`] but the settings revision, for a statement that selects the
/// revision beside them once (#5773).
macro_rules! head_object_facts {
    () => {
        concat!(
            "h.ehr_id AS access_ehr_id, h.template_id AS access_template, ",
            "h.committed_at AS access_recorded, ",
            "(SELECT t.origins FROM version t WHERE t.tier = h.tier AND t.vo_id = h.vo_id ",
            "AND t.sys_version = h.trunk_head_sys_version) AS access_origins, ",
            "h.root_archetype AS access_archetype, "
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
pub mod marks;
pub mod node_repo;
pub mod node_write;
pub mod party_heads;
pub mod party_reverse;
pub mod party_source;
pub mod policy_register;
pub mod promoted;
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

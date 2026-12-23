// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `sea-query` identifier vocabulary for the relations the AQL SQL generator
//! builds against.
//!
//! No openEHR spec governs the SQL schema — this is our own PG19-native
//! design.
//!
//! It covers the relations the generator reads and nothing else. A
//! relation reached only through a static, compile-time-checked `sqlx::query!`
//! needs no entry, because that query is checked against the live schema
//! already; an entry it could not use would be a second, unchecked copy of the
//! DDL.

/// `ehr` — one row per EHR.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum Ehr {
    /// The `ehr` table itself.
    #[iden = "ehr"]
    Table,
    /// `id` — the EHR id (`EHR.ehr_id`), a uuidv7.
    Id,
    /// `system_id` — the system that created this EHR, stored at creation and
    /// never mutated (not the live service configuration).
    SystemId,
    /// `time_created` — the server-computed EHR creation instant.
    TimeCreated,
    /// `subject_id` — denormalized copy of the current
    /// `EHR_STATUS.subject.external_ref.id.value`, backing the
    /// one-EHR-per-subject unique index.
    SubjectId,
    /// `subject_namespace` — denormalized copy of the current
    /// `EHR_STATUS.subject.external_ref.namespace`.
    SubjectNamespace,
    /// `is_queryable` — promoted copy of the current `EHR_STATUS.is_queryable`,
    /// backing the AQL full-population gate.
    IsQueryable,
    /// `is_modifiable` — promoted copy of the current
    /// `EHR_STATUS.is_modifiable`, backing the content-write guard.
    IsModifiable,
    /// `restricted_at` — when restriction of processing was recorded for the
    /// whole EHR (GDPR Art. 18(2)); `NULL` = unrestricted.
    RestrictedAt,
    /// `research_objected_at` — when the subject objected to research
    /// processing (GDPR Art. 21(6)); `NULL` = no objection.
    ResearchObjectedAt,
    /// `research_objection_ground` — the controller's recorded public-interest
    /// ground for overriding the objection; `NULL` while it stands.
    ResearchObjectionGround,
}

/// `commit_audit` — `AUDIT_DETAILS` of every committed change.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum CommitAudit {
    /// The `commit_audit` table itself.
    #[iden = "commit_audit"]
    Table,
    /// `id` — the audit row id (a uuidv7).
    Id,
    /// `time_committed` — the server-computed commit instant, never
    /// client-supplied.
    TimeCommitted,
    /// `system_id` — `AUDIT_DETAILS.system_id`.
    SystemId,
    /// `change_type` — the `audit_change_type` terminology-group code.
    ChangeType,
    /// `description` — the canonical `DV_TEXT` fragment of
    /// `AUDIT_DETAILS.description` (0..1), as JSONB.
    Description,
    /// `committer` — the canonical `PARTY_PROXY` of the committer, as JSONB.
    Committer,
    /// `attestation` — the `ATTESTATION`-declared attributes as JSONB when the
    /// commit audit is an `ATTESTATION`, else NULL.
    Attestation,
}

/// `commit_audit_facts` — the facts of every commit audit, which the
/// `commit_audit` view reads with their shared part.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum CommitAuditFacts {
    /// The `commit_audit_facts` table itself.
    #[iden = "commit_audit_facts"]
    Table,
    /// `id` — the audit row id (a uuidv7).
    Id,
    /// `shared` — the `commit_audit_shared` row of the audit.
    Shared,
    /// `committer` — the canonical `PARTY_PROXY` of a committer in a patient
    /// context, as JSONB, when the shared part holds none.
    Committer,
}

/// `commit_audit_shared` — the parts of commit audits that name no record
/// subject, one row for each distinct content.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum CommitAuditShared {
    /// The `commit_audit_shared` table itself.
    #[iden = "commit_audit_shared"]
    Table,
    /// `id` — the row id.
    Id,
    /// `committer` — the canonical `PARTY_PROXY` of a committer outside a
    /// patient context, as JSONB.
    Committer,
}

/// `vo_attestation` — the `ATTESTATION`s of a version, at committal and
/// after it (RM common master06 §Attestation).
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum VoAttestation {
    /// The `vo_attestation` table itself.
    #[iden = "vo_attestation"]
    Table,
    /// `tier` — the storage tier, and the partition key: `hot` or `cold`.
    Tier,
    /// `id` — the attestation row id (a uuidv7).
    Id,
    /// `vo_id` — the versioned object of the attested version.
    VoId,
    /// `sys_version` — the commit ordinal of the attested version.
    SysVersion,
    /// `time_committed` — the commit instant of the attestation.
    TimeCommitted,
    /// `at_committal` — whether the attestation was on the version at
    /// committal rather than added afterwards.
    AtCommittal,
    /// `data` — the canonical `ATTESTATION`, verbatim.
    Data,
}

/// `version` — one write-once row per version of a versioned object.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum VersionRow {
    /// The `version` table itself.
    #[iden = "version"]
    Table,
    /// `tier` — the storage tier, and the partition key: `hot` or `cold`.
    Tier,
    /// `vo_id` — the versioned object's id (the `object_id` of every
    /// `OBJECT_VERSION_ID` in its tree).
    VoId,
    /// `kind` — the versioned object's RM type (`COMPOSITION`, `EHR_STATUS`,
    /// `FOLDER`, a demographic party type, …).
    Kind,
    /// `ehr_id` — the owning EHR, or `NULL` for a demographic party.
    EhrId,
    /// `sys_version` — the opaque per-object commit ordinal (1..n across trunk
    /// AND branch commits); the key of `node` / `vo_attestation`, and NOT the
    /// wire version number.
    SysVersion,
    /// `trunk_version` — `VERSION_TREE_ID` first part: the wire version number
    /// on a trunk row, the fork point on a branch row.
    TrunkVersion,
    /// `branch_number` — `VERSION_TREE_ID` second part; `0` = trunk row.
    BranchNumber,
    /// `branch_version` — `VERSION_TREE_ID` third part; `0` = trunk row.
    BranchVersion,
    /// `lifecycle_state` — the `version_lifecycle_state` code (`523` is the
    /// content-less logical delete).
    LifecycleState,
    /// `creating_system_id` — the immutable middle segment of this version's
    /// `OBJECT_VERSION_ID`, reconstructed from storage and never live config.
    CreatingSystemId,
    /// `preceding_version_uid` — `ORIGINAL_VERSION.preceding_version_uid` as a
    /// full `OBJECT_VERSION_ID`; `NULL` for a first version.
    PrecedingVersionUid,
    /// `signature` — `VERSION.signature`, opaque radix-64.
    Signature,
    /// `signature_client_supplied` — whether the signature arrived verbatim
    /// from the committing client rather than being generated here.
    SignatureClientSupplied,
    /// `wrapped_original` — the `IMPORTED_VERSION` discriminator and the
    /// wrapped `ORIGINAL_VERSION`'s own wrapper-level provenance.
    WrappedOriginal,
    /// `other_input_version_uids` — the merge provenance of an
    /// `ORIGINAL_VERSION`; `NULL` when the version is not a merge.
    OtherInputVersionUids,
    /// `origins` — the distinct originating systems of the body.
    Origins,
    /// `contribution_id` — the CONTRIBUTION this version was committed in.
    ContributionId,
    /// `commit_audit_id` — this version's own `AUDIT_DETAILS` row.
    CommitAuditId,
    /// `template_id` — the OPT the content was validated against; `NULL` for
    /// template-less content.
    TemplateId,
    /// `stable_compatible` — whether the released openEHR generation set can
    /// express this version's body.
    StableCompatible,
    /// `committed_at` — the commit instant copied from the commit audit; the
    /// store's whole temporal axis.
    CommittedAt,
    /// `body` — the canonical openEHR JSON bytes, verbatim.
    Body,
    /// `content_key` — the version in the same object whose node rows hold
    /// this version's content: `content_sys_version` where the content
    /// equalled the preceding tip's at commit, else `sys_version`, stored by
    /// the generated column; every join from a version row to its node rows
    /// reads it (#4415).
    ContentKey,
}

/// `access_settings` — the projected `EHR_ACCESS` settings of each EHR that
/// carries them, with their settings class and facts.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum AccessSettings {
    /// The `access_settings` table itself.
    #[iden = "access_settings"]
    Table,
    /// `ehr_id` — the EHR.
    EhrId,
    /// `held_closed` — the stored settings do not read, so the EHR is held
    /// closed.
    HeldClosed,
    /// `class_id` — the settings class; `NULL` when held closed.
    ClassId,
    /// `facts` — the values the class sets aside, as a JSON array.
    Facts,
    /// `settings` — the `ACCESS_DIRECTIVE_SETTINGS` in canonical JSON;
    /// `NULL` when held closed.
    Settings,
}

/// `party_relationship_target` — the party domain's target-side index of
/// the relationships a party carries inline, one row per interval over which
/// the source's trunk named the target.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum RelationshipTarget {
    /// The `party_relationship_target` table itself.
    #[iden = "party_relationship_target"]
    Table,
    /// `target_party_id` — the container the relationship's target names.
    TargetPartyId,
    /// `source_vo_id` — the container of the party that carries it.
    SourceVoId,
    /// `valid_to` — when the source's trunk stopped naming the target;
    /// `NULL` while its trunk head names it.
    ValidTo,
}

/// `vo_head` — the one mutable row per versioned object.
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum VoHead {
    /// The `vo_head` table itself.
    #[iden = "vo_head"]
    Table,
    /// `vo_id` — the versioned object, and the primary key.
    VoId,
    /// `kind` — the versioned object's RM type.
    Kind,
    /// `ehr_id` — the owning EHR, or `NULL` for a demographic party.
    EhrId,
    /// `tier` — the tier the object's version and node rows sit in.
    Tier,
    /// `head_sys_version` — the greatest `sys_version` on ANY lineage: the
    /// RM's `latest_version`.
    HeadSysVersion,
    /// `trunk_head_sys_version` — the greatest `sys_version` on the trunk:
    /// `LATEST_VERSION`.
    TrunkHeadSysVersion,
    /// `trunk_head_content_key` — the trunk head's `version.content_key`: the
    /// `sys_version` whose node rows hold its content (#4944).
    TrunkHeadContentKey,
    /// `lifecycle_state` — the lifecycle state of the trunk head.
    LifecycleState,
    /// `template_id` — the template of the trunk head.
    TemplateId,
    /// `root_archetype` — the `archetype_node_id` of the trunk head's root
    /// (#5782).
    RootArchetype,
    /// `committed_at` — the trunk head's commit instant.
    CommittedAt,
    /// `episodes` — the keys of the episodes of care the trunk head is placed
    /// in; `NULL` when it is placed in none (#6413).
    Episodes,
    /// `restricted_at` — when restriction of processing was recorded for this
    /// object; `NULL` = unrestricted.
    RestrictedAt,
    /// `person_withheld_until` — until when an EHDS Art. 3(3) delay withholds
    /// this object from the person; `NULL` or past = not withheld.
    PersonWithheldUntil,
    /// `retention_hold_at` — when a retention hold was placed; `NULL` = none.
    RetentionHoldAt,
    /// `archived_at` — when the object moved to the cold tier; `NULL` while
    /// hot.
    ArchivedAt,
    /// `archive_reason` — the reason the caller gave for archiving.
    ArchiveReason,
    /// `policy_party_at` — party schema only: when a version of the party
    /// was first a policy party; `NULL` = never (#5485).
    PolicyPartyAt,
}

/// `node` — the decomposed content: one row per RM structure node, per
/// version (nested-set indexed).
#[derive(Debug, Clone, Copy, sea_query::Iden)]
pub enum Node {
    /// The `node` table itself.
    #[iden = "node"]
    Table,
    /// `tier` — the storage tier, and the partition key: `hot` or `cold`.
    Tier,
    /// `vo_id` — the versioned object this node belongs to.
    VoId,
    /// `sys_version` — the `version` commit ordinal this node belongs to.
    SysVersion,
    /// `num` — the node's pre-order number within the version (root = 0).
    Num,
    /// `num_cap` — the highest `num` in this node's subtree, so the subtree is
    /// the closed interval `num..=num_cap` (this is what AQL CONTAINS joins on).
    NumCap,
    /// `parent_num` — the `num` of the parent structure node (the root points
    /// at itself).
    ParentNum,
    /// `ehr_id` — the owning EHR, denormalized onto every node for
    /// EHR-scoped querying.
    EhrId,
    /// `rm_type` — the node's full RM type name (never an alias).
    RmType,
    /// `archetype` — the node's `archetype_node_id` when it carries one.
    Archetype,
    /// `arch_entity` — the `qualified_rm_entity` of a full archetype HRID,
    /// lowercased; `NULL` on at/id-code nodes.
    ArchEntity,
    /// `arch_concept` — the full `domain_concept` of a full archetype HRID
    /// (specialisation segments included), lowercased, so a parent query
    /// matches a child by prefix.
    ArchConcept,
    /// `arch_major` — the major version of a full archetype HRID; `NULL` on
    /// at/id-code nodes.
    ArchMajor,
    /// `name` — the node's `name.value`.
    Name,
    /// `name_code` — the `code_string` of the node's `name/defining_code` when
    /// its name is coded; `NULL` otherwise.
    NameCode,
    /// `name_terminology` — the `terminology_id` of that defining code.
    NameTerminology,
    /// `path` — the node's own step under its parent (`events1.`), empty on
    /// the root; reassembly places the row under `parent_num`, and an AQL
    /// attribute step matches it with `parent_num` bound.
    Path,
    /// `data` — the node's canonical openEHR JSON fragment, structure children
    /// pruned, without the keys the row's columns hold
    /// ([`crate::storage::slim`]); `NULL` when nothing remains. Read it through
    /// `ext.node_fragment`, never bare.
    Data,
    /// `context_start` — the promoted `EVENT_CONTEXT.start_time.value` of the
    /// `COMPOSITION` root row; `NULL` elsewhere and on a context-less
    /// persistent composition.
    ContextStart,
    /// `value_type` — the RM type of the `ELEMENT` value the typed value
    /// columns hold; `NULL` when `data` holds the value.
    ValueType,
    /// `value_num` — a `DV_QUANTITY` or `DV_COUNT` magnitude, or a
    /// `DV_ORDINAL` value.
    ValueNum,
    /// `value_text` — the text of a typed value ([`crate::storage::slim::TypedValue`]).
    ValueText,
    /// `value_code` — the code string of a coded typed value.
    ValueCode,
    /// `value_terminology` — the terminology id of that code.
    ValueTerminology,
    /// `rm_version` — the `archetype_details/rm_version` of a row whose
    /// archetype header the fragment leaves out
    /// ([`crate::storage::header::Header`]); `NULL` when `data` holds it.
    RmVersion,
    /// `language` — the code of a `language` the fragment leaves out.
    Language,
    /// `encoding` — the code of an `encoding` the fragment leaves out.
    Encoding,
    /// `origin_compact` — `TRUE` when `data` holds `origin` as the value
    /// string of its `DV_DATE_TIME` ([`crate::storage::compact::Compact`]).
    OriginCompact,
    /// `time_compact` — `TRUE` when `data` holds `time` as the value string
    /// of its `DV_DATE_TIME`.
    TimeCompact,
    /// `party_self` — `TRUE` when `data` leaves out a `subject` of exactly
    /// `PARTY_SELF`.
    PartySelf,
    /// `uid_derived` — `TRUE` when the root row's `data` leaves out the `uid`
    /// of its version.
    UidDerived,
    /// `event_time` — the time of an event row or the origin of a history
    /// row, as `ext.openehr_timestamp` reads it (#6022).
    EventTime,
}

/// The RM types `idx_node_hot_ehr_entry` leaves out of its rows: a statement
/// that binds only other types finds an EHR's rows of those types through it.
pub const NODE_EHR_TYPE_UNINDEXED: [&str; 10] = [
    "ELEMENT",
    "ITEM_TREE",
    "ITEM_LIST",
    "ITEM_SINGLE",
    "ITEM_TABLE",
    "HISTORY",
    "POINT_EVENT",
    "INTERVAL_EVENT",
    "EVENT_CONTEXT",
    "ACTIVITY",
];

#[cfg(test)]
mod tests {
    use super::*;
    use sea_query::{Expr, ExprTrait as _, Iden as _, PostgresQueryBuilder, Query};

    /// The relations the emitter names, and the baseline files that declare
    /// them, each in its final shape.
    const DDL: &[(&str, &str)] = &[
        (
            "ehr",
            include_str!("../../migrations/clinical/0001_baseline_ehr.sql"),
        ),
        (
            "version",
            include_str!("../../migrations/clinical/0003_baseline_change_control.sql"),
        ),
        (
            "vo_head",
            include_str!("../../migrations/clinical/0003_baseline_change_control.sql"),
        ),
        (
            "commit_audit",
            include_str!("../../migrations/clinical/0003_baseline_change_control.sql"),
        ),
        (
            "vo_attestation",
            include_str!("../../migrations/clinical/0003_baseline_change_control.sql"),
        ),
        (
            "node",
            include_str!("../../migrations/clinical/0004_baseline_node.sql"),
        ),
        (
            "access_settings",
            include_str!("../../migrations/clinical/0009_baseline_access.sql"),
        ),
        (
            "party_relationship_target",
            include_str!("../../migrations/party/0004_baseline_relationships_and_tags.sql"),
        ),
    ];

    /// The `CREATE TABLE {table} ( … )` body, comments stripped before the
    /// parentheses are counted: the DDL documents itself in prose, and an
    /// interval written `[a, b)` would otherwise close the table early and
    /// hide every column after it.
    fn create_table_body(table: &str) -> String {
        if let Some(columns) = view_columns(table) {
            return columns;
        }
        let head = format!("CREATE TABLE {table} (");
        let body = DDL
            .iter()
            .filter(|(name, _)| *name == table)
            .find_map(|(_, file)| file.split_once(&head))
            .unwrap_or_else(|| panic!("no `{head}` in the migration sets"))
            .1;
        let code: String = body
            .lines()
            .map(|line| line.split("--").next().unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n");
        let mut depth = 1usize;
        for (i, ch) in code.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return code.get(..i).unwrap_or_default().to_owned();
                    }
                }
                _ => {}
            }
        }
        panic!("unterminated CREATE TABLE {table} in the migration sets");
    }

    /// The output columns of the view `table`, one per line as a table body
    /// declares them, when the migration sets declare `table` as a view.
    fn view_columns(table: &str) -> Option<String> {
        let head = format!("CREATE VIEW {table} AS");
        let body = DDL
            .iter()
            .filter(|(name, _)| *name == table)
            .find_map(|(_, file)| file.split_once(&head))?
            .1;
        let select = body
            .split_once("FROM")?
            .0
            .trim()
            .trim_start_matches("SELECT");
        Some(
            select
                .split(',')
                .filter_map(|item| item.split_whitespace().last())
                .map(|column| format!("{} x", column.rsplit('.').next().unwrap_or(column)))
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    /// Whether `body` declares a column named exactly `col` — a line whose
    /// trimmed text is `col` followed by a non-identifier character (so `num`
    /// does not match the `num_cap` declaration).
    fn declares_column(body: &str, col: &str) -> bool {
        body.lines().any(|line| {
            let t = line.trim_start();
            t.strip_prefix(col)
                .is_some_and(|rest| rest.starts_with([' ', '\t']))
        })
    }

    /// The `node` columns the catalog names.
    fn node_columns() -> Vec<String> {
        vec![
            Node::Tier.to_string(),
            Node::VoId.to_string(),
            Node::SysVersion.to_string(),
            Node::Num.to_string(),
            Node::NumCap.to_string(),
            Node::ParentNum.to_string(),
            Node::EhrId.to_string(),
            Node::RmType.to_string(),
            Node::Archetype.to_string(),
            Node::ArchEntity.to_string(),
            Node::ArchConcept.to_string(),
            Node::ArchMajor.to_string(),
            Node::Name.to_string(),
            Node::NameCode.to_string(),
            Node::NameTerminology.to_string(),
            Node::Path.to_string(),
            Node::Data.to_string(),
            Node::ContextStart.to_string(),
            Node::ValueType.to_string(),
            Node::ValueNum.to_string(),
            Node::ValueText.to_string(),
            Node::ValueCode.to_string(),
            Node::ValueTerminology.to_string(),
            Node::RmVersion.to_string(),
            Node::Language.to_string(),
            Node::Encoding.to_string(),
        ]
    }

    /// Every catalog entry, as `(table, [column, …])`, rendered through the
    /// derive rather than retyped.
    fn catalog() -> Vec<(String, Vec<String>)> {
        vec![
            (
                Ehr::Table.to_string(),
                vec![
                    Ehr::Id.to_string(),
                    Ehr::SystemId.to_string(),
                    Ehr::TimeCreated.to_string(),
                    Ehr::SubjectId.to_string(),
                    Ehr::SubjectNamespace.to_string(),
                    Ehr::IsQueryable.to_string(),
                    Ehr::IsModifiable.to_string(),
                    Ehr::RestrictedAt.to_string(),
                    Ehr::ResearchObjectedAt.to_string(),
                    Ehr::ResearchObjectionGround.to_string(),
                ],
            ),
            (
                CommitAudit::Table.to_string(),
                vec![
                    CommitAudit::Id.to_string(),
                    CommitAudit::TimeCommitted.to_string(),
                    CommitAudit::SystemId.to_string(),
                    CommitAudit::ChangeType.to_string(),
                    CommitAudit::Description.to_string(),
                    CommitAudit::Committer.to_string(),
                    CommitAudit::Attestation.to_string(),
                ],
            ),
            (
                VersionRow::Table.to_string(),
                vec![
                    VersionRow::Tier.to_string(),
                    VersionRow::VoId.to_string(),
                    VersionRow::Kind.to_string(),
                    VersionRow::EhrId.to_string(),
                    VersionRow::SysVersion.to_string(),
                    VersionRow::TrunkVersion.to_string(),
                    VersionRow::BranchNumber.to_string(),
                    VersionRow::BranchVersion.to_string(),
                    VersionRow::LifecycleState.to_string(),
                    VersionRow::CreatingSystemId.to_string(),
                    VersionRow::PrecedingVersionUid.to_string(),
                    VersionRow::Signature.to_string(),
                    VersionRow::SignatureClientSupplied.to_string(),
                    VersionRow::WrappedOriginal.to_string(),
                    VersionRow::OtherInputVersionUids.to_string(),
                    VersionRow::Origins.to_string(),
                    VersionRow::ContributionId.to_string(),
                    VersionRow::CommitAuditId.to_string(),
                    VersionRow::TemplateId.to_string(),
                    VersionRow::StableCompatible.to_string(),
                    VersionRow::CommittedAt.to_string(),
                    VersionRow::Body.to_string(),
                    VersionRow::ContentKey.to_string(),
                ],
            ),
            (
                VoHead::Table.to_string(),
                vec![
                    VoHead::VoId.to_string(),
                    VoHead::Kind.to_string(),
                    VoHead::EhrId.to_string(),
                    VoHead::Tier.to_string(),
                    VoHead::HeadSysVersion.to_string(),
                    VoHead::TrunkHeadSysVersion.to_string(),
                    VoHead::TrunkHeadContentKey.to_string(),
                    VoHead::LifecycleState.to_string(),
                    VoHead::TemplateId.to_string(),
                    VoHead::CommittedAt.to_string(),
                    VoHead::RestrictedAt.to_string(),
                    VoHead::RetentionHoldAt.to_string(),
                    VoHead::ArchivedAt.to_string(),
                    VoHead::ArchiveReason.to_string(),
                ],
            ),
            (
                VoAttestation::Table.to_string(),
                vec![
                    VoAttestation::Tier.to_string(),
                    VoAttestation::Id.to_string(),
                    VoAttestation::VoId.to_string(),
                    VoAttestation::SysVersion.to_string(),
                    VoAttestation::TimeCommitted.to_string(),
                    VoAttestation::AtCommittal.to_string(),
                    VoAttestation::Data.to_string(),
                ],
            ),
            (Node::Table.to_string(), node_columns()),
            (AccessSettings::Table.to_string(), access_settings_columns()),
            (
                RelationshipTarget::Table.to_string(),
                vec![
                    RelationshipTarget::TargetPartyId.to_string(),
                    RelationshipTarget::SourceVoId.to_string(),
                    RelationshipTarget::ValidTo.to_string(),
                ],
            ),
        ]
    }

    /// The `access_settings` columns the catalog names.
    fn access_settings_columns() -> Vec<String> {
        vec![
            AccessSettings::EhrId.to_string(),
            AccessSettings::HeldClosed.to_string(),
            AccessSettings::ClassId.to_string(),
            AccessSettings::Facts.to_string(),
            AccessSettings::Settings.to_string(),
        ]
    }

    #[test]
    fn every_catalog_name_is_declared_by_the_schema() {
        for (table, columns) in catalog() {
            let body = create_table_body(&table);
            for column in columns {
                assert!(
                    declares_column(&body, &column),
                    "the catalog names `{table}.{column}`, which `CREATE TABLE {table}` does not \
                     declare in the migration sets — schema drift"
                );
            }
        }
    }

    #[test]
    fn the_table_names_render_exactly() {
        assert_eq!(Ehr::Table.to_string(), "ehr");
        assert_eq!(CommitAudit::Table.to_string(), "commit_audit");
        assert_eq!(VersionRow::Table.to_string(), "version");
        assert_eq!(VoHead::Table.to_string(), "vo_head");
        assert_eq!(Node::Table.to_string(), "node");
        assert_eq!(VoAttestation::Table.to_string(), "vo_attestation");
        assert_eq!(AccessSettings::Table.to_string(), "access_settings");
        assert_eq!(
            RelationshipTarget::Table.to_string(),
            "party_relationship_target"
        );
    }

    #[test]
    fn builds_a_node_query() {
        let (sql, _) = Query::select()
            .column((Node::Table, Node::Num))
            .from(Node::Table)
            .and_where(Expr::col(Node::RmType).eq("OBSERVATION"))
            .build(PostgresQueryBuilder);
        assert_eq!(
            sql,
            r#"SELECT "node"."num" FROM "node" WHERE "rm_type" = $1"#
        );
    }

    /// The emitter names every column through this catalog: no `col(alias,
    /// "literal")`, no `Expr::col(Alias::new("literal"))`, and no
    /// `.column(Alias::new("literal"))` in any `.rs` file under `aql/sql/`.
    ///
    /// The catalog exists for the typo protection a string cannot give, and a
    /// column that drops out of the schema has to be a failing test rather
    /// than a runtime SQL error. `derived_col` is the sanctioned exception and
    /// is why the scan is spelled on the `col(` token: a subquery's or a
    /// set-returning function's output column is declared by no relation, so
    /// the catalog cannot name it. The directory is walked, so a module added
    /// to the emitter is scanned without being registered here.
    #[test]
    fn the_emitter_names_no_column_as_a_string() {
        // `expr.rs` defines `col` and `derived_col` themselves, so its two
        // definition lines are the one place the tokens appear without naming
        // a column.
        const DEFINITIONS: &[&str] = &[
            "pub(super) fn col(alias: &str, column: impl IntoIden) -> Expr {",
            "pub(super) fn derived_col(alias: &str, name: &str) -> Expr {",
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/aql/sql");
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .expect("the AQL emitter directory is readable")
            .map(|entry| entry.expect("a readable directory entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "rs"))
            .collect();
        files.sort();
        assert!(
            files.len() >= 6,
            "the scan found only {} emitter files under {}",
            files.len(),
            dir.display()
        );
        let mut offenders = Vec::new();
        for path in &files {
            let source = std::fs::read_to_string(path).expect("an emitter file is readable");
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            for (number, line) in source.lines().enumerate() {
                if DEFINITIONS.contains(&line.trim()) {
                    continue;
                }
                let raw_column = is_string_column(line, "col(")
                    || line.contains("Expr::col(Alias::new(\"")
                    || line.contains(".column(Alias::new(\"");
                if raw_column {
                    offenders.push(format!(
                        "{}:{}: {}",
                        name.as_deref().unwrap_or("?"),
                        number + 1,
                        line.trim()
                    ));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "the AQL emitter names a column as a string instead of through `crate::db::iden`; \
             use the catalog, or `derived_col` for a column no relation declares:\n{}",
            offenders.join("\n")
        );
    }

    /// Whether `line` calls `token` — as a whole word, so `Expr::col(` and
    /// `derived_col(` do not match `col(` — with a string literal in its
    /// second argument.
    fn is_string_column(line: &str, token: &str) -> bool {
        let mut rest = line;
        while let Some(at) = rest.find(token) {
            let leads = rest
                .get(..at)
                .and_then(|before| before.chars().next_back())
                .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != ':');
            let args = rest.get(at + token.len()..).unwrap_or_default();
            let second = args.find(',').and_then(|comma| args.get(comma + 1..));
            if leads && second.is_some_and(|s| s.trim_start().starts_with('"')) {
                return true;
            }
            rest = args;
        }
        false
    }

    #[test]
    fn the_unindexed_types_are_the_ehr_entry_index_exclusions() {
        let ddl = include_str!("../../migrations/clinical/0018_ehr_entry_index.sql");
        let index = ddl
            .split_once("CREATE INDEX idx_node_hot_ehr_entry")
            .and_then(|(_, rest)| rest.split_once(';'))
            .expect("the EHR type index is declared")
            .0;
        let excluded = index
            .split_once("NOT IN (")
            .and_then(|(_, rest)| rest.split_once(')'))
            .expect("the index excludes a list of types")
            .0;
        let declared: Vec<&str> = excluded
            .split(',')
            .map(|t| t.trim().trim_matches('\''))
            .collect();
        assert_eq!(declared, NODE_EHR_TYPE_UNINDEXED);
    }
}

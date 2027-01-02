// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an erasure reaches (#8670, GDPR Art. 17): a record that holds a row in
//! every table a record can have one in is erased, and no table names a part of
//! it afterwards but the ones listed here, each with its reason. A table that
//! is neither filled nor listed fails the case, so a new one is given its place
//! in the erasure. No openEHR spec governs the tables: our own design.

use std::collections::BTreeSet;

use ferroehr::db::acquire::acquire;
use ferroehr::error::ServiceError;
use ferroehr::ids::{EhrId, VoId};
use ferroehr::service::FerroEhrService;
use ferroehr::service::ehr::scope::Unscoped;
use ferroehr::service::ehr_index::types::SubjectRef;
use openehr_rm::prelude::{Extract, PartyRelationship};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool};
use uuid::Uuid;

use crate::admin_fixture::{party_relationship, person, repository};
use crate::fixtures::{
    attestation_by, change_type, commit_audit, committer, composition, create_ehr_subject,
    create_relationship, folder, lifecycle, uv,
};

/// The clinical tables that hold nothing of an EHR.
const NOT_OF_AN_EHR: &[(&str, &str)] = &[
    (
        "access_care",
        "the care of a PERSON, by a digest of its subject; goes with the PERSON",
    ),
    ("access_care_state", "how far the care projection is"),
    (
        "access_class",
        "a shape of access settings, with every value of an EHR taken out",
    ),
    (
        "access_fence",
        "the revision of the access rules, by a keyed digest",
    ),
    (
        "access_policy_version",
        "the access policy, which is no EHR's",
    ),
    (
        "access_projection_state",
        "whether the projection was filled",
    ),
    ("adl2_artefact", "a definition"),
    ("archetype_store", "a definition"),
    ("audit_reservation", "the id of an audit event under way"),
    (
        "blob_collected",
        "the digest of an erased image, until it is gone and a day after",
    ),
    ("category_map", "a definition"),
    (
        "commit_audit_shared",
        "what names no record subject; commit_audit_erasure holds that",
    ),
    ("definition_revision", "a counter"),
    (
        "document_deletion",
        "the id of an erased document and when, which an import, a load and a replay ask",
    ),
    ("dpop_proof", "a proof of a token"),
    ("event_outbox_horizon", "a position"),
    ("event_outbox_reader", "a position"),
    ("instance", "a server process"),
    ("policy_register", "the policies in force"),
    ("policy_revision", "a counter"),
    (
        "record_doubt",
        "a pseudonym in question; goes with the question of the party domain",
    ),
    ("retention_policy", "a definition"),
    ("stored_query", "a definition"),
    ("template_ref", "a definition"),
    ("template_store", "a definition"),
    ("usage_report_counter", "a count"),
    ("usage_report_instance", "an installation"),
    ("usage_report_window", "a count"),
    ("withdrawal_head", "a position"),
];

/// The clinical tables that name an erased EHR, by its id alone.
pub(crate) const KEPT_OF_AN_EHR: &[(&str, &str)] = &[
    ("ehr_deletion", "that and when it was erased"),
    ("event_outbox", "the notice to each reader (GDPR Art. 19)"),
    (
        "withdrawal",
        "the journal repeats the erasure after a restore",
    ),
    ("withdrawal_note", "the same, until the server took it up"),
];

/// The party tables that hold nothing of a PERSON.
const NOT_OF_A_PERSON: &[(&str, &str)] = &[
    ("access_fence_key", "a key"),
    ("access_fence_mode", "a mode"),
    ("audit_reservation", "the id of an audit event under way"),
    ("binding_group_revision", "a counter of a GROUP"),
    ("binding_key_space", "an issuer"),
    ("binding_lease", "a server process"),
    ("binding_patient_mapping", "a digest of the configuration"),
    ("binding_state", "whether the binding was filled"),
    (
        "blob_collected",
        "the digest of an erased image, until it is gone and a day after",
    ),
    ("event_outbox_horizon", "a position"),
    ("event_outbox_reader", "a position"),
    ("party_pending_step", "a step of an upgrade"),
    ("pmir_feed", "a position"),
    ("pmir_subscription", "a subscription"),
    ("scim_deactivation", "a count"),
    ("scim_group", "a GROUP"),
    ("withdrawal_head", "a position"),
];

/// The party tables that name an erased PERSON.
pub(crate) const KEPT_OF_A_PERSON: &[(&str, &str)] = &[
    (
        "commit_audit_shared",
        "a professional who wrote in a record stays its author (GDPR Art. 17(3))",
    ),
    (
        "binding_stamp",
        "tells the other replicas that the party changed",
    ),
    (
        "binding_grant_stamp",
        "tells the other replicas that the party changed",
    ),
    ("event_outbox", "the notice to each reader (GDPR Art. 19)"),
    ("party_deletion", "that and when it was erased"),
    (
        "withdrawal",
        "the journal repeats the erasure after a restore",
    ),
    ("withdrawal_note", "the same, until the server took it up"),
];

/// A row of the EHR `$1` in each table no commit of [`filled`] writes one in.
const OF_THE_EHR: &[&str] = &[
    "INSERT INTO clinical.blob_ref (tier, vo_id, sys_version, uri) \
     SELECT tier, vo_id, sys_version, 's3://blobs/cafe' FROM clinical.version WHERE ehr_id = $1",
    "INSERT INTO clinical.version_notice (vo_id, sys_version, notices) \
     SELECT vo_id, sys_version, '[{}]' FROM clinical.version WHERE ehr_id = $1 \
     ON CONFLICT DO NOTHING",
    "INSERT INTO clinical.version_without_template (vo_id) \
     SELECT vo_id FROM clinical.vo_head WHERE ehr_id = $1 ON CONFLICT DO NOTHING",
    "INSERT INTO clinical.access_delay (ehr_id, vo_id, basis, withheld_until) \
     SELECT ehr_id, vo_id, 'professional', now() + interval '1 day' \
     FROM clinical.vo_head WHERE ehr_id = $1",
    "INSERT INTO clinical.event_outbox_withheld (reader, seq, contribution_id, ehr_id, envelope) \
     SELECT 'omop', seq, contribution_id, ehr_id, envelope \
     FROM clinical.event_outbox WHERE ehr_id = $1",
    "INSERT INTO clinical.undone_merge_decision \
         (merge_id, ehr_id, vo_id, decision, reason, decided_by, done_at) \
     SELECT gen_random_uuid(), ehr_id, vo_id, 'leave', 'it stands right', 'a person', now() \
     FROM clinical.vo_head WHERE ehr_id = $1",
    "INSERT INTO clinical.moved_document_back \
         (vo_id, ehr_id, act, dismissed_at, said_by, reason, operator) \
     SELECT vo_id, ehr_id, gen_random_uuid(), now(), 'a person', 'it belongs there', 'an operator' \
     FROM clinical.vo_head WHERE ehr_id = $1",
    "INSERT INTO clinical.access_settings (ehr_id, vo_id, sys_version, held_closed, default_access) \
     SELECT ehr_id, vo_id, 1, true, 'restricted' \
     FROM clinical.vo_head WHERE ehr_id = $1 AND kind = 'EHR_ACCESS' ON CONFLICT DO NOTHING",
];

/// The values [`OF_THE_PERSON`] writes that name the PERSON to somebody.
const VALUES_OF_THE_PERSON: &[&str] = &["login-of-8686", "number-of-8686", "subject-of-8686"];

/// A row of the PERSON `$1` in each table only a deployment's party mapping or the
/// identity feed fills.
const OF_THE_PERSON: &[&str] = &[
    "INSERT INTO party.blob_ref (tier, vo_id, sys_version, uri) \
     SELECT tier, vo_id, sys_version, 's3://blobs/cafe' FROM party.version WHERE vo_id = $1",
    "INSERT INTO party.item_tag (target_vo_id, target_type, key, value) \
     VALUES ($1, 'PERSON', 'ward', 'four')",
    "INSERT INTO party.party_relationship_target (target_party_id, source_vo_id, valid_from, valid_to) \
     VALUES ($1, gen_random_uuid(), now() - interval '2 days', now() - interval '1 day')",
    "INSERT INTO party.binding_caller_fact (holder_id, ordinal, kind, party_id, terminology_id, \
         code_string, lifecycle_state, role_validity, validity) \
     VALUES ($1, 900, 'role', $1, 'local', 'nurse', '532', '(,)', '(,)')",
    "INSERT INTO party.binding_caller_fact_party (party_id, stamped_xid) \
     VALUES ($1, pg_current_xact_id()) ON CONFLICT DO NOTHING",
    "INSERT INTO party.binding_capability (role_id, ordinal, operation, performer_id, \
         lifecycle_state, role_validity, validity) \
     VALUES (gen_random_uuid(), 900, 'read', $1, '532', '(,)', '(,)')",
    "INSERT INTO party.binding_care_validity (vo_id, version_uid, effective_until, policy_version) \
     VALUES ($1, 'a version', current_date, 'a policy')",
    "INSERT INTO party.binding_carried_writer (vo_id, sys_version, writer_id) \
     VALUES (gen_random_uuid(), 1, $1)",
    "INSERT INTO party.binding_client (party_id, issuer, client_id, lifecycle_state) \
     VALUES ($1, 'https://issuer.example', 'a client', '532')",
    "INSERT INTO party.binding_identifier (party_id, selector, issuer, identifier_type, value, \
         lifecycle_state, folded) \
     VALUES ($1, 'key', 'https://issuer.example', 'login', 'login-of-8686', '532', \
         'login-of-8686')",
    "INSERT INTO party.binding_membership (group_id, member_id) VALUES (gen_random_uuid(), $1)",
    "INSERT INTO party.binding_patient_identifier (holder_id, ordinal, issuer, identifier_type, \
         value, lifecycle_state) \
     VALUES ($1, 900, 'urn:example', 'number', 'number-of-8686', '532')",
    "INSERT INTO party.binding_provider (party_id, issuer, id) VALUES ($1, 'urn:example', 'two')",
    "INSERT INTO party.binding_record_subject (holder_id, ordinal, namespace, subject_id, \
         lifecycle_state) \
     VALUES ($1, 900, 'patients', 'subject-of-8686', '532')",
    "INSERT INTO party.binding_representation (representative_id, subject_id, validity, \
         relationship_id, basis_terminology, basis_code, provider_issuer, provider_id) \
     VALUES ($1, gen_random_uuid(), '{(,)}', gen_random_uuid(), 'local', 'parent', \
         'urn:example', 'two')",
    "INSERT INTO party.scim_contact_erasure (party_id, erased_at) VALUES ($1, now())",
    "INSERT INTO party.pmir_identity (pix_id, person_id, announced) \
     VALUES ('theirs', $1, '[[\"patients\", \"subject-of-8686\"]]'), ('another', NULL, '[]')",
    "INSERT INTO party.pmir_closed_number (person_id) VALUES ($1)",
    "INSERT INTO party.pmir_question (id, namespace, value, state, patients, without, since, stated) \
     SELECT gen_random_uuid(), 'patients', b.subject_id, 'open', '{theirs}', '{}', now(), true \
     FROM party.binding_record_subject b WHERE b.holder_id = $1 AND b.ordinal = 900",
    "INSERT INTO party.pmir_question_decision (id, question, decision, patient, decided_by, reason, \
         operator) \
     SELECT gen_random_uuid(), q.id, 'answer', 'theirs', 'a clinician', 'subject-of-8686 is theirs', \
         'an operator' FROM party.pmir_question q WHERE q.patients = '{theirs}' AND $1 IS NOT NULL",
    "INSERT INTO party.pmir_number_claim (id, issuer, value, identifier_type, pix_id) \
     SELECT gen_random_uuid(), 'urn:example', 'number-of-8686', 'number', 'theirs' WHERE $1 IS NOT NULL",
    "INSERT INTO party.pmir_message (message_id, issuer, client_id, state, reason, identities, events) \
     SELECT 'refused', 'an issuer', 'a client', 'refused', 'contested', '{theirs}', \
         jsonb_build_array(jsonb_build_object('kind', 'update', 'id', 'theirs', 'identifiers', \
             jsonb_build_array(jsonb_build_object('system', 'urn:example', 'value', \
                 'number-of-8686')), 'person', $1::text))",
    "INSERT INTO party.pmir_merge (id, message_id, merged_pix, survivor_pix, merged_person, \
         subjects, survivor_subjects) \
     VALUES (gen_random_uuid(), 'refused', 'theirs', 'another', $1, \
         '[[\"patients\", \"subject-of-8686\"]]', '[]')",
    "INSERT INTO party.pmir_suppression (message_id, holder_id, kind, namespace, value) \
     VALUES ('refused', $1, 'identifier', 'urn:example', 'number-of-8686')",
    "INSERT INTO party.pmir_waiting (id, pix_id, person_id, survivor_pix, survivor_person, namespace, \
         value, message_id) \
     VALUES (gen_random_uuid(), 'theirs', $1, 'another', gen_random_uuid(), NULL, NULL, 'refused'), \
         (gen_random_uuid(), 'theirs', $1, NULL, NULL, 'patients', 'subject-of-8686', 'refused')",
    "INSERT INTO party.pmir_left_out_number (waiting_id, issuer, value, identifier_type) \
     SELECT id, 'urn:example', 'number-of-8686', 'number' FROM party.pmir_waiting \
     WHERE person_id = $1 AND survivor_pix IS NOT NULL",
    "INSERT INTO party.access_fence_party (party_id, revision, xact) \
     VALUES ($1, 1, pg_current_xact_id()) ON CONFLICT DO NOTHING",
];

/// Each of `statements` run for `object`.
async fn run(pool: &PgPool, statements: &'static [&'static str], object: Uuid) {
    for &statement in statements {
        let written = sqlx::query(statement).bind(object).execute(pool).await;
        written.unwrap_or_else(|e| panic!("{statement}: {e}"));
    }
}

/// The tables of `schema`, a partitioned one by its parent.
async fn tables(pool: &PgPool, schema: &str) -> BTreeSet<String> {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relkind IN ('r', 'p') AND c.relname <> '_sqlx_migrations' \
           AND NOT EXISTS (SELECT 1 FROM pg_inherits i WHERE i.inhrelid = c.oid)",
    )
    .bind(schema)
    .fetch_all(pool)
    .await
    .expect("the tables");
    names.into_iter().collect()
}

/// The tables of `schema` with a row whose text holds one of `ids`.
pub(crate) async fn naming(pool: &PgPool, schema: &str, ids: &[String]) -> BTreeSet<String> {
    let patterns: Vec<String> = ids.iter().map(|id| format!("%{id}%")).collect();
    let mut found = BTreeSet::new();
    for table in tables(pool, schema).await {
        let sql = format!(
            "SELECT EXISTS (SELECT 1 FROM {schema}.{table} AS held \
             WHERE held::text LIKE ANY ($1))"
        );
        let named: bool = sqlx::query_scalar(AssertSqlSafe(sql))
            .bind(&patterns)
            .fetch_one(pool)
            .await
            .unwrap_or_else(|e| panic!("{table}: {e}"));
        if named {
            found.insert(table);
        }
    }
    found
}

pub(crate) fn listed(tables: &[(&str, &str)]) -> BTreeSet<String> {
    tables
        .iter()
        .map(|(table, _)| (*table).to_owned())
        .collect()
}

/// The ids of the versioned objects `objects`, their CONTRIBUTIONs and commit
/// audits in `schema`.
async fn parts(pool: &PgPool, schema: &str, objects: &[Uuid]) -> Vec<String> {
    let sql = format!(
        "WITH v AS (SELECT * FROM {schema}.version WHERE vo_id = ANY ($1)), \
              c AS (SELECT contribution_id AS id FROM v UNION \
                    SELECT contribution_id FROM {schema}.vo_attestation WHERE vo_id = ANY ($1)) \
         SELECT vo_id::text FROM v UNION SELECT commit_audit_id::text FROM v \
         UNION SELECT id::text FROM c \
         UNION SELECT k.commit_audit_id::text FROM {schema}.contribution k JOIN c ON c.id = k.id"
    );
    sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(objects)
        .fetch_all(pool)
        .await
        .expect("the parts")
}

/// An EHR, the id of its subject and the ids of its parts.
struct Filled {
    ehr: EhrId,
    subject: String,
    parts: Vec<String>,
}

impl Filled {
    async fn of(pool: &PgPool, ehr: EhrId, subject: String) -> Self {
        let objects: Vec<Uuid> =
            sqlx::query_scalar("SELECT vo_id FROM clinical.vo_head WHERE ehr_id = $1")
                .bind(ehr)
                .fetch_all(pool)
                .await
                .expect("its objects");
        let parts = parts(pool, "clinical", &objects).await;
        assert!(parts.len() > 4, "it holds something: {parts:?}");
        Self {
            ehr,
            subject,
            parts,
        }
    }

    /// Nothing names a part of it or its subject, and only the listed tables name it.
    async fn is_gone(&self, pool: &PgPool, how: &str) {
        let mut parts = self.parts.clone();
        parts.push(self.subject.clone());
        let left = naming(pool, "clinical", &parts).await;
        assert!(left.is_empty(), "{how}: a part of it is left in {left:?}");
        let left = naming(pool, "clinical", &[self.ehr.to_string()]).await;
        let more: Vec<_> = left.difference(&listed(KEPT_OF_AN_EHR)).cloned().collect();
        assert!(more.is_empty(), "{how}: it is still named by {more:?}");
        assert!(
            left.contains("ehr_deletion"),
            "{how}: that it was erased is kept"
        );
        assert!(left.contains("event_outbox"), "{how}: the readers are told");
    }
}

/// A new COMPOSITION in a CONTRIBUTION, attested at its commit, whose change type
/// says more than its code and its text.
fn attested(name: &str) -> Value {
    let mut audit = commit_audit("249", "creation", "author");
    audit["change_type"]["language"] = json!({
        "_type": "CODE_PHRASE",
        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "ISO_639-1" },
        "code_string": "en"
    });
    json!({
        "lifecycle_state": lifecycle("532"),
        "commit_audit": audit,
        "attestations": [attestation_by("reviewer", "authorised", false)],
        "data": composition(name)
    })
}

/// A CONTRIBUTION that attests the version `uid` later.
pub(crate) fn attesting(uid: &str) -> Value {
    json!({
        "versions": [{
            "preceding_version_uid": { "value": uid },
            "lifecycle_state": lifecycle("532"),
            "commit_audit": commit_audit("666", "attestation", "reviewer"),
            "attestations": [{
                "_type": "UPDATE_ATTESTATION",
                "change_type": change_type("666", "attestation"),
                "committer": committer("reviewer"),
                "reason": { "_type": "DV_TEXT", "value": "authorised" },
                "is_pending": false,
                "proof": "proof-bytes"
            }]
        }],
        "audit": commit_audit("666", "attestation", "reviewer")
    })
}

/// The `OBJECT_VERSION_ID` of the first version of an object of `kind` that
/// `column` ties to `id`.
async fn first_version(pool: &PgPool, table: &str, column: &str, id: Uuid, kind: &str) -> String {
    let sql = format!(
        "SELECT vo_id::text || '::' || creating_system_id || '::' || trunk_version \
         FROM {table} WHERE {column} = $1 AND kind = $2 ORDER BY committed_at, vo_id LIMIT 1"
    );
    sqlx::query_scalar(AssertSqlSafe(sql))
        .bind(id)
        .bind(kind)
        .fetch_one(pool)
        .await
        .expect("a version")
}

/// An EHR with a row in every table that can hold one of it, in the cold tier
/// when it is `archived`.
async fn filled(pool: &PgPool, svc: &FerroEhrService, name: &str, archived: bool) -> Filled {
    let subject = format!("subject-8670-{name}");
    let of = SubjectRef::person(subject.clone(), "patients".to_owned());
    let ehr = create_ehr_subject(svc, &of).await;
    let body = json!({
        "audit": commit_audit("249", "creation", "author"),
        "versions": [attested("one"), attested("two")]
    });
    Box::pin(svc.create_ehr_contribution(ehr, body))
        .await
        .expect("a CONTRIBUTION of two attested members");
    let uid = first_version(pool, "clinical.version", "ehr_id", ehr.0, "COMPOSITION").await;
    Box::pin(svc.create_ehr_contribution(ehr, attesting(&uid)))
        .await
        .expect("a later attestation");
    svc.target_tags_replace(
        ehr,
        crate::fixtures::at(crate::fixtures::vo_of(&uid)),
        "COMPOSITION",
        vec![crate::item_tag_fixture::ehr_tag("ward", Some("four"), None)],
        None,
    )
    .await
    .expect("a tag");
    svc.create_directory(ehr, uv(&folder("root"), "249", None))
        .await
        .expect("a directory");
    svc.put_retention_anchor(ehr, "nl", None, None)
        .await
        .expect("a retention anchor");
    svc.restrict_processing(ehr, None, "gdpr-18-1-c", None)
        .await
        .expect("a restriction");
    // One in force would hold the erasure back (`restricted_erasures`).
    svc.lift_restriction(ehr, None).await.expect("its lift");
    if archived {
        svc.archive_ehrs(&[ehr]).await.expect("archived");
    }
    sqlx::query(
        "INSERT INTO clinical.event_outbox_reader (reader, last_seq, active) \
         VALUES ('omop', 0, true) ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await
    .expect("a reader");
    run(pool, OF_THE_EHR, ehr.0).await;
    Filled::of(pool, ehr, subject).await
}

/// One EHR alone, and two at once in the cold tier. The one beside them keeps
/// all it has.
#[tokio::test]
async fn an_erased_ehr_leaves_nothing_in_the_clinical_domain() {
    let (_db, pool, svc) = repository().await;
    let alone = filled(&pool, &svc, "alone", false).await;
    let (one, two) = (
        filled(&pool, &svc, "one", true).await,
        filled(&pool, &svc, "two", true).await,
    );
    let beside = filled(&pool, &svc, "beside", false).await;

    let mut ids = beside.parts.clone();
    ids.push(beside.ehr.to_string());
    let held = naming(&pool, "clinical", &ids).await;
    let mut expected = tables(&pool, "clinical").await;
    for (table, _) in NOT_OF_AN_EHR {
        assert!(expected.remove(*table), "no table {table}");
    }
    for table in ["ehr_deletion", "withdrawal", "withdrawal_note"] {
        assert!(expected.remove(table), "no table {table}");
    }
    assert_eq!(
        held, expected,
        "a table is filled here and emptied by the erasure, or listed with its reason"
    );

    svc.admin_ehr_delete(alone.ehr).await.expect("erased");
    alone.is_gone(&pool, "alone").await;
    let both = [one.ehr, two.ehr];
    let erased = svc.admin_ehr_delete_all(Some(&both)).await;
    assert_eq!(erased.expect("both erased"), 2);
    one.is_gone(&pool, "with another, archived").await;
    two.is_gone(&pool, "with another, archived").await;
    assert_eq!(
        naming(&pool, "clinical", &ids).await,
        held,
        "the one beside"
    );
}

/// RM common master06 §Attestation: at the commit of a version and at any time after
/// it. The replay of the journal after a restore erases such an EHR too.
#[tokio::test]
async fn an_attested_ehr_is_erased_again_after_a_restore() {
    use crate::journal_replay::{begun, gone, journal, lost, replayed};
    let (_db, pool, svc) = repository().await;
    let place = crate::withdrawals::Place::new();
    let record = filled(&pool, &svc, "restored", false).await;
    let stores = [begun(&pool, &place, "clinical").await];
    let line = vec![gone(record.ehr.0)];
    lost(&pool, &journal(&place, "clinical"), line).await;
    replayed(&svc, &stores).await;
    record.is_gone(&pool, "by the journal").await;
}

/// RM common master06 §Copying: a version that came from another system keeps its
/// original commit beside its own.
#[tokio::test]
async fn an_imported_ehr_leaves_nothing_in_the_clinical_domain() {
    let (_from, source) = crate::fixtures::service().await;
    let extracted = crate::fixtures::seed_extract_ehr(&source).await.0;
    let exported = source
        .export_ehr(extracted, &Unscoped)
        .await
        .expect("an extract");
    let (_db, pool, svc) = repository().await;
    let extract = openehr_its::json::from_canonical_value::<Extract>(&exported);
    svc.import_ehr(None, extract.expect("an EXTRACT"), &Unscoped)
        .await
        .expect("imported");
    let ehr: EhrId = sqlx::query_scalar("SELECT id FROM clinical.ehr")
        .fetch_one(&pool)
        .await
        .expect("the one EHR");
    run(&pool, OF_THE_EHR.get(..4).expect("the first"), ehr.0).await;
    let record = Filled::of(&pool, ehr, "no-such-subject".to_owned()).await;
    svc.admin_ehr_delete(ehr).await.expect("erased");
    record.is_gone(&pool, "imported").await;
}

/// A document that went to an EHR after a merge was undone names it from another one. A move
/// that stopped half way is settled with the erasure and names nothing (#8711).
#[tokio::test]
async fn a_move_into_an_erased_ehr_goes_with_it() {
    let (_db, pool, svc) = repository().await;
    let from = crate::fixtures::create_ehr(&svc).await;
    let to = crate::fixtures::create_ehr(&svc).await;
    let moved = "INSERT INTO clinical.undone_merge_decision (merge_id, ehr_id, vo_id, decision, \
                     reason, decided_by, to_ehr_id, moved_from) \
                 VALUES (gen_random_uuid(), $1, gen_random_uuid(), 'move', 'not theirs', \
                     'a person', $2, 'a version')";
    for (ehr, to) in [(from, to), (from, from)] {
        let written = sqlx::query(moved).bind(ehr).bind(to).execute(&pool).await;
        written.expect("a move");
    }
    svc.admin_ehr_delete(to).await.expect("erased");
    let left: Vec<(String, Option<EhrId>, bool)> = sqlx::query_as(
        "SELECT decision, to_ehr_id, done_at IS NOT NULL FROM clinical.undone_merge_decision \
         ORDER BY decision",
    )
    .fetch_all(&pool)
    .await
    .expect("the moves");
    let settled = ("leave".to_owned(), None, true);
    let other = ("move".to_owned(), Some(from), false);
    assert_eq!(left, [settled, other], "the other move stands");
}

/// A CONTRIBUTION under way when the erasure begins ends first, and goes with the EHR.
#[tokio::test]
async fn a_commit_under_way_goes_with_the_ehr() {
    let (_db, pool, svc) = repository().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let mut conn = acquire(&pool).await.expect("a connection");
    let mut writing = sqlx::Connection::begin(&mut *conn).await.expect("begun");
    let audit: Uuid = sqlx::query_scalar(
        "INSERT INTO clinical.commit_audit_facts (change_type, shared) \
         SELECT '249', min(id) FROM clinical.commit_audit_shared RETURNING id",
    )
    .fetch_one(&mut *writing)
    .await
    .expect("an audit");
    sqlx::query("INSERT INTO clinical.contribution (ehr_id, commit_audit_id) VALUES ($1, $2)")
        .bind(ehr)
        .bind(audit)
        .execute(&mut *writing)
        .await
        .expect("a CONTRIBUTION");
    let ends = async {
        let mut waits = false;
        for _ in 0..600 {
            waits = sqlx::query_scalar(
                "SELECT EXISTS (SELECT FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock')",
            )
            .fetch_one(&pool)
            .await
            .expect("the sessions");
            if waits {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        writing.commit().await.expect("committed");
        waits
    };
    let (erased, waited) = tokio::join!(svc.admin_ehr_delete(ehr), ends);
    erased.expect("erased");
    assert!(waited, "the erasure waits for the commit");
    let left = naming(&pool, "clinical", &[audit.to_string()]).await;
    assert!(left.is_empty(), "the commit is left in {left:?}");
}

/// GDPR Art. 12(4): an erasure that is not done says what stands in its way, and
/// leaves the whole record.
#[tokio::test]
async fn an_erasure_that_cannot_be_done_says_what_holds_it() {
    let (_db, pool, svc) = repository().await;
    let record = filled(&pool, &svc, "held", false).await;
    let before = naming(&pool, "clinical", &record.parts).await;
    for statement in [
        "CREATE TABLE clinical.added_later \
             (contribution_id uuid REFERENCES clinical.contribution (id))",
        "INSERT INTO clinical.added_later SELECT id FROM clinical.contribution",
    ] {
        let done = sqlx::query(statement).execute(&pool).await;
        done.expect("a table without a place in the erasure");
    }
    let refused = svc.admin_ehr_delete(record.ehr).await.expect_err("held");
    assert!(matches!(refused, ServiceError::Conflict(_)), "{refused}");
    let said = refused.message();
    assert!(said.contains("added_later"), "{said}");
    assert!(!said.contains("fkey"), "no constraint: {said}");
    let mut after = naming(&pool, "clinical", &record.parts).await;
    assert!(after.remove("added_later"));
    assert_eq!(after, before, "nothing of it went");
}

/// An erasure is one transaction, so one the database cancelled is not done by asking again
/// alone, and whoever asked is told what to raise (#8775).
#[tokio::test]
async fn a_cancelled_erasure_says_which_limit_to_raise() {
    let (_db, pool, svc) = repository().await;
    let ehr = crate::fixtures::create_ehr(&svc).await;
    let sql = "CREATE FUNCTION cancelled() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN \
             RAISE EXCEPTION 'canceling statement' USING ERRCODE = '57014'; END $$; \
         CREATE TRIGGER cancelled BEFORE DELETE ON ehr FOR EACH ROW EXECUTE FUNCTION cancelled()";
    crate::stated_commit_texts::in_schema(&pool, "clinical", sql).await;
    let refused = svc.admin_ehr_delete(ehr).await.expect_err("cancelled");
    assert!(matches!(refused, ServiceError::Overloaded(_)), "{refused}");
    let said = refused.message();
    assert!(said.contains("database.statement_timeout"), "{said}");
    assert!(!said.contains("shortly"), "{said}");
}

/// A PERSON with an attested version, a relationship, a tag and a row in every
/// table the party mapping fills.
#[tokio::test]
async fn an_erased_person_leaves_nothing_in_the_party_domain() {
    let (_db, pool, svc) = repository().await;
    let name = |name: &str| {
        json!([{ "_type": "ELEMENT", "archetype_node_id": "at0003",
                 "name": { "_type": "DV_TEXT", "value": "name" },
                 "value": { "_type": "DV_TEXT", "value": name } }])
    };
    let mut version = attested("unused");
    version["data"] = person("Erased", &name("Nobody Erased"));
    let body = json!({
        "audit": commit_audit("249", "creation", "author"), "versions": [version]
    });
    Box::pin(svc.demographic_contribution_create(body))
        .await
        .expect("an attested PERSON");
    let erased: Uuid = sqlx::query_scalar("SELECT vo_id FROM party.vo_head")
        .fetch_one(&pool)
        .await
        .expect("the one party");
    let uid = first_version(&pool, "party.version", "vo_id", erased, "PERSON").await;
    Box::pin(svc.demographic_contribution_create(attesting(&uid)))
        .await
        .expect("a later attestation");
    let beside = uv(&person("Beside", &name("Nobody Beside")), "249", None);
    let beside = crate::fixtures::create_party(&svc, beside)
        .await
        .expect("another PERSON");
    let (from, to) = (erased.to_string(), beside.to_string());
    let related = party_relationship("knows", &from, &to);
    let related = create_relationship(&svc, uv::<PartyRelationship, _>(&related, "249", None))
        .await
        .expect("a relationship");
    run(&pool, OF_THE_PERSON, erased).await;

    let own = [erased.to_string(), related.to_string()];
    let mut ids = parts(&pool, "party", &[erased, related.0]).await;
    ids.extend(VALUES_OF_THE_PERSON.iter().map(|value| (*value).to_owned()));
    let held = naming(&pool, "party", &ids).await;
    let mut expected = tables(&pool, "party").await;
    for (table, _) in NOT_OF_A_PERSON {
        assert!(expected.remove(*table), "no table {table}");
        assert!(!held.contains(*table), "{table} holds a part of a PERSON");
    }
    for (table, _) in KEPT_OF_A_PERSON {
        assert!(expected.remove(*table), "no table {table}");
    }
    let missing: Vec<_> = expected.difference(&held).collect();
    assert!(
        missing.is_empty(),
        "{missing:?} is filled here and emptied by the erasure, or listed with its reason"
    );

    svc.physical_party_delete(VoId(erased))
        .await
        .expect("erased");
    let left = naming(&pool, "party", &own).await;
    let more: Vec<_> = left
        .difference(&listed(KEPT_OF_A_PERSON))
        .cloned()
        .collect();
    assert!(more.is_empty(), "the PERSON is still named by {more:?}");
    ids.retain(|id| !own.contains(id));
    ids.push("Nobody Erased".to_owned());
    let left = naming(&pool, "party", &ids).await;
    assert!(left.is_empty(), "a part of it is left in {left:?}");
    let stands = naming(&pool, "party", &[to]).await;
    assert!(stands.contains("vo_head"), "the other PERSON stands");
}

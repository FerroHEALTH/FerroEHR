// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The BALP `AuditEvent`, DICOM message and search tokens a stored entry
//! renders, held to committed goldens (#6322); `FERROEHR_BLESS_GOLDEN=1`
//! writes them again.

use secrecy::ExposeSecret as _;

use super::super::Projection;
use super::{EHR, classified_read, events, policy};
use crate::access_log::entry::entry_of;
use crate::access_log::retention::stated;
use crate::system_log::event::AuditEvent;
use crate::system_log::render::CompiledPolicy;
use crate::system_log::retention::LogRetention;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_rm::draft::access_log::access_log::access_log_entry::AccessLogEntry;

/// The uid every golden entry carries, so its documents are deterministic.
const UID: &str = "0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f00";

/// The events of the golden set: the parity set, a classified read whose
/// origins are all on the record, and a read the map did not classify.
fn golden_events(policy: &CompiledPolicy) -> Vec<(&'static str, AuditEvent, Option<&'static str>)> {
    let mut all = events(policy);
    let mut uncapped = classified_read(policy);
    uncapped.origin_count = Some(2);
    all.push(("uncapped read", uncapped, Some("subject-1")));
    let mut unclassified = classified_read(policy);
    unclassified.category = None;
    unclassified.category_map_digest = None;
    unclassified.origins = vec!["cdr.example.org".to_owned()];
    unclassified.origin_count = Some(1);
    unclassified.ehr_id = Some(EHR.to_owned());
    all.push(("unclassified read", unclassified, None));
    for (_, event, _) in &mut all {
        event.timestamp = "2026-11-13T10:15:30.123456Z".parse().expect("an instant");
    }
    all
}

/// The entry `event` writes, with the golden uid.
fn written(event: &AuditEvent, subject: Option<&str>) -> AccessLogEntry {
    let mut entry = entry_of(
        event,
        subject,
        "cdr.example.org",
        stated(
            Some(jiff::civil::date(2031, 11, 13)),
            &LogRetention::default(),
        ),
    )
    .expect("an entry");
    entry.uid = HierObjectId::new(UID).expect("a uid");
    entry
}

/// The index row `event`'s entry is stored with: its request and resource
/// ids.
fn index_of(event: &AuditEvent) -> crate::access_log::intake::IndexRow {
    crate::access_log::intake::IndexRow {
        action: event.action.as_code(),
        outcome: 0,
        principal: None,
        patient_id: None,
        resource_id: event.object_id.clone(),
        request_id: event.request_id.clone(),
        client_ip: None,
        ehr_id: None,
        render_policy: Vec::new(),
    }
}

/// `entry` stored as the store stores it, indexed with its request and
/// resource ids, and read back as every reader reads it.
fn stored(entry: &AccessLogEntry, event: &AuditEvent) -> AccessLogEntry {
    let document = crate::access_log::intake::IntakeEntry::read_back(entry, index_of(event))
        .expect("the entry is stored and read back");
    serde_json::from_str(&document).expect("the entry reads back")
}

/// The golden of one event: its BALP `AuditEvent`, its DICOM message and the
/// search tokens of its rendering.
fn golden(
    projection: &Projection<'_>,
    policy: &CompiledPolicy,
    event: &AuditEvent,
    subject: Option<&str>,
) -> serde_json::Value {
    let entry = written(event, subject);
    let read = stored(&entry, event);
    let tokens: Vec<serde_json::Value> =
        crate::system_log::store::entries::entry_tokens(&read, policy)
            .into_iter()
            .map(|token| serde_json::json!([token.parameter, token.system, token.code]))
            .collect();
    let balp = projection.audit_event(&read, 7).expect("a BALP AuditEvent");
    let dicom = projection.audit_message(&read, 7).expect("a DICOM message");
    serde_json::json!({
        "balp": balp,
        "dicom": String::from_utf8(dicom.expose_secret().to_vec()).expect("UTF-8"),
        "tokens": tokens,
    })
}

/// Every document a reader gets from a stored entry is the golden written
/// before the entry was stored as compact facts.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "a test switch that rewrites the committed goldens, no server configuration"
)]
fn a_stored_entry_renders_its_goldens() {
    let policy = policy();
    let projection = Projection {
        context: &policy.context,
        categories: &policy.categories,
    };
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/access_log/projection/tests/golden");
    let bless = std::env::var_os("FERROEHR_BLESS_GOLDEN").is_some();
    for (name, event, subject) in golden_events(&policy) {
        let path = dir.join(format!("{}.json", name.replace(' ', "-")));
        let mut text = serde_json::to_string_pretty(&golden(&projection, &policy, &event, subject))
            .expect("a golden");
        text.push('\n');
        if bless {
            std::fs::create_dir_all(&dir).expect("the golden directory");
            std::fs::write(&path, &text).expect("the golden is written");
            continue;
        }
        let want = std::fs::read_to_string(&path).expect("the golden is committed");
        assert_eq!(text, want, "{name}: the documents differ from the golden");
    }
}

/// Two entries stored with the same row and shared parts, which differ only in
/// their uid, their time and their request and resource ids, have the same
/// search tokens, so the index derives them once for both (#7213).
#[test]
fn entries_differing_only_in_their_columns_have_the_same_tokens() {
    let policy = policy();
    for (name, event, subject) in golden_events(&policy) {
        let mut other_event = event.clone();
        other_event.timestamp = "2026-12-01T08:00:00.654321Z".parse().expect("an instant");
        if other_event.request_id.is_some() {
            other_event.request_id = Some("0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned());
        }
        if let Some(version) = event.object_id.as_deref().and_then(other_version) {
            other_event.object_id = Some(version);
        }
        let entry = written(&event, subject);
        let mut other = written(&other_event, subject);
        other.uid = HierObjectId::new("0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f99").expect("a uid");
        let parts = crate::access_log::intake::IntakeEntry::parts_of(&entry, index_of(&event))
            .expect("the entry is stored");
        let other_parts =
            crate::access_log::intake::IntakeEntry::parts_of(&other, index_of(&other_event))
                .expect("the other entry is stored");
        assert_eq!(parts, other_parts, "{name}: the stored parts");
        let tokens = |entry: &AccessLogEntry, event: &AuditEvent| {
            crate::system_log::store::entries::entry_tokens(&stored(entry, event), &policy)
        };
        assert_eq!(
            tokens(&entry, &event),
            tokens(&other, &other_event),
            "{name}: the search tokens"
        );
    }
}

/// Another version of the system and tree `object` names, when it names a
/// version, which the `resource_id` column holds; any other object stays in
/// the row part and makes another derivation.
fn other_version(object: &str) -> Option<String> {
    let (_, rest) = object.split_once("::")?;
    Some(format!("5b6c7d8e-9f0a-4b1c-8d2e-3f4a5b6c7d8e::{rest}"))
}

/// The writer renders an entry's search tokens from the entry it holds, and
/// they are those of the entry as the store gives it back, which every reader
/// renders (#7552).
#[test]
fn the_writer_renders_the_tokens_of_the_stored_entry() {
    let policy = policy();
    for (name, event, subject) in golden_events(&policy) {
        let entry = written(&event, subject);
        assert_eq!(
            crate::system_log::store::entries::entry_tokens(&entry, &policy),
            crate::system_log::store::entries::entry_tokens(&stored(&entry, &event), &policy),
            "{name}: the search tokens"
        );
    }
}

/// The writer keeps an entry's search tokens by its render policy and stored
/// parts: entries differing only in their columns share the key, and the
/// same parts under another policy do not (#7552).
#[test]
fn the_writer_keys_the_tokens_by_the_policy_and_the_stored_parts() {
    let policy = policy();
    for (name, event, subject) in golden_events(&policy) {
        let later = AuditEvent {
            timestamp: "2026-12-01T08:00:00.654321Z".parse().expect("an instant"),
            request_id: event
                .request_id
                .as_ref()
                .map(|_| "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned()),
            object_id: event
                .object_id
                .as_deref()
                .and_then(other_version)
                .or_else(|| event.object_id.clone()),
            ..event.clone()
        };
        let mut entry = written(&event, subject);
        let mut other = written(&later, subject);
        other.uid = HierObjectId::new("0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f98").expect("a uid");
        let key = |entry: &mut AccessLogEntry, index| {
            crate::access_log::intake::IntakeEntry::of(entry, Some(index))
                .expect("the entry is stored")
                .token_key()
        };
        let first = key(&mut entry, index_of(&event));
        assert_eq!(first, key(&mut other, index_of(&later)), "{name}: the key");
        let mut elsewhere = index_of(&event);
        elsewhere.render_policy = vec![1];
        assert_ne!(
            first,
            key(&mut entry, elsewhere),
            "{name}: the policy's key"
        );
    }
}

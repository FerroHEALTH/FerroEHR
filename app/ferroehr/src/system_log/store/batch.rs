// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The rows of the batched intake of the system chain: each record's columns
//! computed once, its content digest read from them, and the batch sent as
//! one JSON array that the statement reads element by element, each row
//! naming only the columns it sets, so a column a record leaves empty moves
//! no byte over the wire. No openEHR spec governs audit storage: our own
//! design.

#![expect(
    clippy::disallowed_types,
    reason = "owner-approved 2026-08-03 (#1694 family 6, settled by #1885): the store carries an \
              already-rendered FHIR document, never a typed resource"
)]

use base64::Engine as _;
use ferrohealth_smart::assurance::AssuranceLevel;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

use super::{
    AuditRecord, RecordEnd, access_ehr_id, action_str, binding_columns, categories_json,
    category_basis, category_content_json, category_evidence_json, category_map_digest, event_code,
    justification_json, nonempty_opt, operation, origin_count, origins_json, outcome_smallint,
    resource_class, result_count, roles_json, token_attributes_json,
};
#[cfg(feature = "fhir")]
use crate::access_log::intake::IntakeEntry;
use crate::system_log::AuditError;
use crate::system_log::content_digest::{self, Record};
use crate::system_log::event::ActingMode;
use openehr_rm::draft::access_control::terminology::Confidentiality;

/// The columns of one record as the batched insert writes them, each computed
/// once from its event.
struct Columns<'a> {
    id: uuid::Uuid,
    recorded_at: jiff::Timestamp,
    stored_at: jiff::Timestamp,
    action: String,
    outcome: i16,
    event_code: &'a str,
    operation: Option<&'a str>,
    principal: Option<&'a str>,
    patient_id: Option<&'a str>,
    resource_class: &'a str,
    resource_id: Option<&'a str>,
    client_ip: Option<&'a str>,
    token_id: Option<&'a str>,
    domain: &'a str,
    purpose: Option<&'a str>,
    legal_basis: Option<String>,
    result_count: Option<i64>,
    request_id: Option<&'a str>,
    roles: Option<Value>,
    origins: Option<Value>,
    origin_count: Option<i64>,
    categories: Option<Value>,
    category_basis: Option<&'static str>,
    category_evidence: Option<Value>,
    category_map_digest: Option<String>,
    map_digest: Option<crate::system_log::categories::MapDigest>,
    acting_mode: Option<&'static str>,
    assurance_level: Option<&'static str>,
    assurance_value: Option<&'a str>,
    professional_id: Option<&'a str>,
    justification: Option<Value>,
    retention_ends: Option<String>,
    retention_stated: bool,
    permit: Option<&'a str>,
    issuer: Option<&'a str>,
    client_id: Option<&'a str>,
    ehr_id: Option<&'a str>,
    subject_namespace: Option<&'a str>,
    subject_lookup_failed: bool,
    review: Option<&'static str>,
    category_content: Option<Value>,
    binding: Option<&'static str>,
    party: Option<Value>,
    party_groups: Option<Value>,
    provider: Option<Value>,
    representation: Option<Value>,
    external_fields: Option<Value>,
    agreement: Option<Value>,
    actor_chain: Option<Value>,
    facilities: Option<Value>,
    binding_detail: Option<Value>,
    summary: Option<Value>,
    token_attributes: Option<Value>,
}

/// `value`, with a JSON `null` taken as no value: the column then holds SQL
/// `NULL`, which the content digest writes as it writes a JSON `null`.
fn present(value: Option<Value>) -> Option<Value> {
    value.filter(|value| !value.is_null())
}

impl<'a> Columns<'a> {
    /// The columns of `record`, with the retention end it states (`None` when
    /// it states none), written at `stored_at`; both instants at the
    /// microsecond, the precision the store keeps.
    ///
    /// # Errors
    /// [`AuditError::Render`] when the classified content cannot be written as
    /// JSON.
    fn of(
        record: &'a AuditRecord,
        end: Option<&RecordEnd>,
        stored_at: jiff::Timestamp,
    ) -> Result<Self, AuditError> {
        let AuditRecord { event, subject, .. } = record;
        let (binding, json) = binding_columns(event);
        let [
            party,
            party_groups,
            provider,
            representation,
            external_fields,
            agreement,
            actor_chain,
            facilities,
            binding_detail,
            summary,
        ] = json.map(present);
        Ok(Self {
            id: uuid::Uuid::now_v7(),
            recorded_at: content_digest::to_microsecond(event.timestamp),
            stored_at,
            action: action_str(event),
            outcome: outcome_smallint(event),
            event_code: event_code(event),
            operation: operation(event),
            principal: nonempty_opt(&event.user_id),
            patient_id: subject.as_deref(),
            resource_class: resource_class(event.object),
            resource_id: event.object_id.as_deref(),
            client_ip: event.client_ip.as_deref(),
            token_id: event.token_id.as_deref(),
            domain: event.domain.as_str(),
            purpose: event.purpose.as_deref(),
            legal_basis: event
                .legal_basis
                .map(crate::system_log::event::legal_basis_text),
            result_count: result_count(event),
            request_id: event.request_id.as_deref(),
            roles: present(roles_json(event)),
            origins: present(origins_json(event)),
            origin_count: origin_count(event),
            categories: present(categories_json(event)),
            category_basis: category_basis(event),
            category_evidence: present(category_evidence_json(event)),
            category_map_digest: category_map_digest(event),
            map_digest: event.category_map_digest,
            acting_mode: event.actor.mode.map(ActingMode::as_str),
            assurance_level: event.actor.assurance_level.map(AssuranceLevel::as_str),
            assurance_value: event.actor.assurance_value.as_deref(),
            professional_id: event.actor.professional_id.as_deref(),
            justification: present(justification_json(event)),
            retention_ends: match end {
                Some(RecordEnd::On(date)) => Some(date.to_string()),
                Some(RecordEnd::Never) | None => None,
            },
            retention_stated: end.is_some(),
            permit: event.permit.as_deref(),
            issuer: event.issuer.as_deref(),
            client_id: event.client_id.as_deref(),
            ehr_id: access_ehr_id(event),
            subject_namespace: event.subject_namespace.as_deref(),
            subject_lookup_failed: event.subject_lookup_failed,
            review: event.review.map(Confidentiality::code),
            category_content: present(category_content_json(event)?),
            binding,
            party,
            party_groups,
            provider,
            representation,
            external_fields,
            agreement,
            actor_chain,
            facilities,
            binding_detail,
            summary,
            token_attributes: present(token_attributes_json(event)),
        })
    }

    /// The columns as the content digest reads them, under the policy
    /// `policy` names.
    fn record<'b>(&'b self, policy: &'b [u8]) -> Record<'b> {
        Record {
            id: self.id,
            recorded_at: self.recorded_at,
            stored_at: self.stored_at,
            action: &self.action,
            outcome: self.outcome,
            event_code: self.event_code,
            operation: self.operation,
            principal: self.principal,
            patient_id: self.patient_id,
            resource_class: self.resource_class,
            resource_id: self.resource_id,
            client_ip: self.client_ip,
            token_id: self.token_id,
            domain: self.domain,
            purpose: self.purpose,
            legal_basis: self.legal_basis.as_deref(),
            result_count: self.result_count,
            request_id: self.request_id,
            roles: self.roles.as_ref(),
            origins: self.origins.as_ref(),
            origin_count: self.origin_count,
            categories: self.categories.as_ref(),
            category_basis: self.category_basis,
            category_evidence: self.category_evidence.as_ref(),
            category_map_digest: self.category_map_digest.as_deref(),
            acting_mode: self.acting_mode,
            assurance_level: self.assurance_level,
            assurance_value: self.assurance_value,
            professional_id: self.professional_id,
            justification: self.justification.as_ref(),
            retention_ends: self.retention_ends.as_deref(),
            retention_stated: self.retention_stated,
            permit: self.permit,
            issuer: self.issuer,
            client_id: self.client_id,
            ehr_id: self.ehr_id,
            subject_namespace: self.subject_namespace,
            subject_lookup_failed: self.subject_lookup_failed,
            review: self.review,
            category_content: self.category_content.as_ref(),
            render_policy: policy,
            binding: self.binding,
            party: self.party.as_ref(),
            party_groups: self.party_groups.as_ref(),
            provider: self.provider.as_ref(),
            representation: self.representation.as_ref(),
            external_fields: self.external_fields.as_ref(),
            agreement: self.agreement.as_ref(),
            actor_chain: self.actor_chain.as_ref(),
            facilities: self.facilities.as_ref(),
            binding_detail: self.binding_detail.as_ref(),
            summary: self.summary.as_ref(),
            digest_version: content_digest::VERSION,
            token_attributes: self.token_attributes.as_ref(),
        }
    }
}

/// Declares, from one list, the JSON key each column of a system record
/// carries in its row of the intake ([`Row`]), as the constants of `key`, and
/// the batched insert that reads those rows, [`INSERT_BATCH`]. A key is one
/// letter, so a row spends one byte on each column it names; every key is
/// quoted in the statement, where an unquoted name folds to lower case.
macro_rules! intake {
    (
        $($column:ident $key:literal $type:literal),+ ;
        $($wrapped:ident $wkey:literal $wtype:literal => $select:literal),+ $(,)?
    ) => {
        /// The JSON key of each column in a row of the intake.
        #[expect(non_upper_case_globals, reason = "each key is named by the column it carries")]
        mod key {
            $(pub(super) const $column: &str = $key;)+
            $(pub(super) const $wrapped: &str = $wkey;)+
        }

        /// The batched write of the system records (#6203, #6242, #7710): one
        /// `audit.audit_event` row per object of the JSON array in `$1`
        /// ([`Row`]), a column the object leaves out written as `NULL` (or
        /// `false`), under the render policy whose id is `$2`, stored at `$9`,
        /// and held under the reservation in `$8` by `audit.audit_event_hold`.
        /// The xid is taken in the materialized `own_xid` before any row draws
        /// its position ([`crate::access_log::frontier`]). A record's search
        /// tokens arrive as its tokens in `$3` to `$7`, which
        /// `audit.search_tokens_of` resolves (#6633), or as the ids its writer
        /// learned under the token epoch in `$11`, under key `_`, refused when
        /// retention has moved the epoch since. With `$10` set, the statement
        /// answers the ids it resolved and the epoch.
        // The two tokens of the request a document names (BALP 1.1.4 entity:transaction) are
        // the same on every record, so the statement holds them and a row asks for them by `+`.
        const INSERT_BATCH: &str = concat!(
            "WITH own_xid AS MATERIALIZED (SELECT pg_catalog.pg_current_xact_id() AS taken), \
             lk AS MATERIALIZED (SELECT pg_catalog.pg_advisory_xact_lock_shared( \
             pg_catalog.hashtext('audit.audit_search_token'), 0)), \
             ep AS MATERIALIZED (SELECT coalesce(pg_catalog.pg_sequence_last_value( \
             'audit.audit_search_token_epoch'::regclass), 0) AS epoch FROM lk), \
             pol AS MATERIALIZED (SELECT coalesce((SELECT p.digest FROM audit.audit_render_policy p \
             WHERE p.id = $2::integer), audit.audit_event_intake_unknown_policy($2::integer)) AS digest), \
             req AS MATERIALIZED (SELECT coalesce(array_agg(e.ord::integer), '{}'::integer[]) AS records, \
             count(*)::integer AS n \
             FROM jsonb_array_elements($1::jsonb) WITH ORDINALITY AS e(row, ord) WHERE e.row ? '+'), \
             tok AS MATERIALIZED (SELECT t.record, t.tokens FROM req CROSS JOIN LATERAL \
             audit.search_tokens_of($3::integer[] || req.records || req.records, \
             $4::text[] || array_fill('entity-type'::text, ARRAY[req.n]) \
             || array_fill('entity.identifier=request_id'::text, ARRAY[req.n]), \
             $5::text[] || array_fill( \
             'https://profiles.ihe.net/ITI/BALP/CodeSystem/BasicAuditEntityType'::text, ARRAY[req.n]) \
             || array_fill(NULL::text, ARRAY[req.n]), \
             $6::text[] || array_fill('XrequestId'::text, ARRAY[req.n]) \
             || array_fill(NULL::text, ARRAY[req.n]), \
             $7::boolean[] || array_fill(true, ARRAY[2 * req.n]), jsonb_array_length($1::jsonb)) t), \
             written AS (INSERT INTO audit.audit_event (",
            $(stringify!($column), ", ",)+
            $(stringify!($wrapped), ", ",)+
            "render_policy, search_tokens, stored_at) SELECT ",
            $("v.\"", $key, "\", ",)+
            $($select, ", ",)+
            "pol.digest, CASE WHEN v.\"_\" IS NULL THEN t.tokens::integer[] \
             WHEN ep.epoch = $11::bigint THEN v.\"_\" \
             ELSE audit.audit_event_intake_stale_tokens($11::bigint) END, $9::timestamptz \
             FROM own_xid CROSS JOIN pol CROSS JOIN ep \
             CROSS JOIN LATERAL jsonb_array_elements($1::jsonb) WITH ORDINALITY AS e(row, ord) \
             CROSS JOIN LATERAL jsonb_to_record(e.row) AS v(",
            $("\"", $key, "\" ", $type, ", ",)+
            $("\"", $wkey, "\" ", $wtype, ", ",)+
            "\"_\" integer[]) \
             JOIN tok t ON t.record = e.ord \
             RETURNING seq), \
             hold AS (INSERT INTO audit.audit_event_hold (seq, reserved_by) \
             SELECT w.seq, $8::uuid FROM written w WHERE $8::uuid IS NOT NULL) \
             SELECT t.record, t.tokens::integer[], ep.epoch FROM tok t CROSS JOIN ep \
             WHERE $10::boolean AND t.record = ANY($3::integer[])"
        );
    };
}

intake! {
    id "a" "uuid",
    recorded_at "b" "timestamptz",
    action "c" "text",
    outcome "d" "smallint",
    event_code "e" "text",
    operation "f" "text",
    principal "g" "text",
    patient_id "h" "text",
    resource_class "i" "text",
    resource_id "j" "text",
    client_ip "k" "text",
    token_id "l" "text",
    domain "m" "text",
    purpose "n" "text",
    legal_basis "o" "text",
    result_count "p" "bigint",
    request_id "q" "text",
    roles "r" "jsonb",
    origins "s" "jsonb",
    origin_count "t" "bigint",
    categories "u" "jsonb",
    category_basis "v" "text",
    category_evidence "w" "jsonb",
    acting_mode "y" "text",
    assurance_level "z" "text",
    assurance_value "A" "text",
    professional_id "B" "text",
    justification "C" "jsonb",
    retention_ends "D" "date",
    permit "E" "text",
    issuer "F" "text",
    client_id "G" "text",
    ehr_id "H" "text",
    subject_namespace "I" "text",
    category_content "J" "jsonb",
    binding "K" "text",
    party "L" "jsonb",
    party_groups "M" "jsonb",
    provider "N" "jsonb",
    representation "O" "jsonb",
    external_fields "P" "jsonb",
    agreement "Q" "jsonb",
    actor_chain "R" "jsonb",
    facilities "S" "jsonb",
    binding_detail "T" "jsonb",
    summary "U" "jsonb",
    token_attributes "V" "jsonb",
    review "W" "text";
    category_map_digest "x" "text" => "'sha256:' || encode(decode(v.\"x\", 'base64'), 'hex')",
    retention_stated "X" "boolean" => "coalesce(v.\"X\", false)",
    subject_lookup_failed "Y" "boolean" => "coalesce(v.\"Y\", false)",
    content_digest "Z" "text" => "decode(v.\"Z\", 'base64')",
}

/// Writes `records`, with their retention `ends` (one per record, or none),
/// by [`INSERT_BATCH`] on `conn`, under the policy `policy` names, their
/// search tokens as `tokens` holds them; teaches `known`, when given, the
/// `search_tokens` the statement resolved. Returns each record's id.
///
/// # Errors
/// [`AuditError::Render`] and [`AuditError::Digest`] when a record has no
/// stored form, and [`AuditError::Store`] when the statement fails.
pub(super) async fn insert(
    conn: &mut sqlx::PgConnection,
    records: &[AuditRecord],
    ends: &[RecordEnd],
    policy: &super::writers::Registered,
    tokens: TokenArgs,
    reserved_by: Option<uuid::Uuid>,
    known: Option<&super::known_tokens::KnownTokens>,
) -> Result<Vec<uuid::Uuid>, AuditError> {
    let stored_at = content_digest::to_microsecond(jiff::Timestamp::now());
    let columns = records
        .iter()
        .enumerate()
        .map(|(index, record)| Columns::of(record, ends.get(index), stored_at))
        .collect::<Result<Vec<_>, _>>()?;
    let ids = columns.iter().map(|columns| columns.id).collect();
    let rows = columns
        .iter()
        .zip(records)
        .zip((0..).map(|record| tokens.known.get(record).cloned().flatten()))
        .map(|((columns, written), held)| {
            let record = columns.record(&policy.digest);
            let digest = content_digest::of(&record).map_err(AuditError::Digest)?;
            Ok(Row {
                record,
                digest,
                map_digest: columns.map_digest,
                // A slim build renders no document, so its records carry no token.
                names_request: cfg!(feature = "fhir")
                    && held.is_none()
                    && written.event.names_request(),
                held,
            })
        })
        .collect::<Result<Vec<_>, AuditError>>()?;
    let resolved: Vec<(i32, Vec<i32>, i64)> = sqlx::query_as(INSERT_BATCH)
        .bind(sqlx::types::Json(rows))
        .bind(policy.id)
        .bind(nonempty(tokens.records))
        .bind(nonempty(tokens.parameters))
        .bind(nonempty(tokens.systems))
        .bind(nonempty(tokens.codes))
        .bind(nonempty(tokens.shared))
        .bind(reserved_by)
        .bind(jiff_sqlx::Timestamp::from(stored_at))
        .bind(known.is_some())
        .bind(tokens.epoch)
        .fetch_all(&mut *conn)
        .await?;
    if let Some(known) = known {
        known.learn(tokens.taught, resolved);
    }
    Ok(ids)
}

/// `values`, or `NULL` when there are none: an empty array crosses the wire
/// with its header, `NULL` with four bytes.
fn nonempty<T>(values: Vec<T>) -> Option<Vec<T>> {
    (!values.is_empty()).then_some(values)
}

/// One row of the intake: a record's columns and its content digest, written
/// as a JSON object that names, by its [`key`], each column the record sets,
/// each digest in base64, under `_` the `search_tokens` the writers know its
/// tokens resolved to, and `+` when the statement adds the tokens of its
/// request.
struct Row<'a> {
    record: Record<'a>,
    digest: [u8; 32],
    /// The category map digest, sent as its bytes in base64; the statement
    /// writes the column's `sha256:` text from them.
    map_digest: Option<crate::system_log::categories::MapDigest>,
    names_request: bool,
    held: Option<std::sync::Arc<[i32]>>,
}

impl Serialize for Row<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let r = &self.record;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry(key::id, &r.id)?;
        map.serialize_entry(key::recorded_at, &r.recorded_at)?;
        map.serialize_entry(key::action, r.action)?;
        map.serialize_entry(key::outcome, &r.outcome)?;
        map.serialize_entry(key::event_code, r.event_code)?;
        map.serialize_entry(key::resource_class, r.resource_class)?;
        map.serialize_entry(key::domain, r.domain)?;
        let base64 = base64::engine::general_purpose::STANDARD;
        map.serialize_entry(key::content_digest, &base64.encode(self.digest))?;
        if let Some(map_digest) = self.map_digest {
            map.serialize_entry(key::category_map_digest, &base64.encode(map_digest.bytes()))?;
        }
        let texts = [
            (key::operation, r.operation),
            (key::principal, r.principal),
            (key::patient_id, r.patient_id),
            (key::resource_id, r.resource_id),
            (key::client_ip, r.client_ip),
            (key::token_id, r.token_id),
            (key::purpose, r.purpose),
            (key::legal_basis, r.legal_basis),
            (key::request_id, r.request_id),
            (key::category_basis, r.category_basis),
            (key::acting_mode, r.acting_mode),
            (key::assurance_level, r.assurance_level),
            (key::assurance_value, r.assurance_value),
            (key::professional_id, r.professional_id),
            (key::retention_ends, r.retention_ends),
            (key::permit, r.permit),
            (key::issuer, r.issuer),
            (key::client_id, r.client_id),
            (key::ehr_id, r.ehr_id),
            (key::subject_namespace, r.subject_namespace),
            (key::review, r.review),
            (key::binding, r.binding),
        ];
        for (column, text) in texts {
            if let Some(text) = text {
                map.serialize_entry(column, text)?;
            }
        }
        for (column, count) in [
            (key::result_count, r.result_count),
            (key::origin_count, r.origin_count),
        ] {
            if let Some(count) = count {
                map.serialize_entry(column, &count)?;
            }
        }
        for (column, set) in [
            (key::retention_stated, r.retention_stated),
            (key::subject_lookup_failed, r.subject_lookup_failed),
        ] {
            if set {
                map.serialize_entry(column, &true)?;
            }
        }
        let documents = [
            (key::roles, r.roles),
            (key::origins, r.origins),
            (key::categories, r.categories),
            (key::category_evidence, r.category_evidence),
            (key::justification, r.justification),
            (key::category_content, r.category_content),
            (key::party, r.party),
            (key::party_groups, r.party_groups),
            (key::provider, r.provider),
            (key::representation, r.representation),
            (key::external_fields, r.external_fields),
            (key::agreement, r.agreement),
            (key::actor_chain, r.actor_chain),
            (key::facilities, r.facilities),
            (key::binding_detail, r.binding_detail),
            (key::summary, r.summary),
            (key::token_attributes, r.token_attributes),
        ];
        for (column, document) in documents {
            if let Some(document) = document {
                map.serialize_entry(column, document)?;
            }
        }
        if self.names_request {
            map.serialize_entry("+", &1)?;
        }
        if let Some(held) = &self.held {
            map.serialize_entry("_", &**held)?;
        }
        map.end()
    }
}

/// The tokens of a write's records, flattened into the arrays
/// `audit.search_tokens_of` takes: each token with its record's 1-based
/// position and whether it belongs to the record's shared set.
#[derive(Debug, Default)]
pub(crate) struct TokenArgs {
    /// The 1-based position of each token's record.
    pub(crate) records: Vec<i32>,
    /// Each token's ITI-81 parameter.
    pub(crate) parameters: Vec<&'static str>,
    /// Each token's system.
    pub(crate) systems: Vec<Option<String>>,
    /// Each token's code.
    pub(crate) codes: Vec<Option<String>>,
    /// Whether each token belongs to its record's shared set.
    pub(crate) shared: Vec<bool>,
    /// How many records the write holds.
    #[cfg(feature = "fhir")]
    pub(crate) count: i32,
    /// The `search_tokens` the writers know each record's tokens resolved
    /// to, sent in place of the tokens; empty when the write names none.
    pub(crate) known: Vec<Option<std::sync::Arc<[i32]>>>,
    /// The token epoch the `known` sets were learned under, when there is
    /// one.
    pub(crate) epoch: Option<i64>,
    /// The tokens of each record sent as text, by its 1-based position and
    /// whether it names its request, which the written statement teaches the
    /// writers.
    pub(crate) taught: Vec<(i32, bool, super::known_tokens::Tokens)>,
}

#[cfg(feature = "fhir")]
impl TokenArgs {
    /// The arrays of the tokens of `records`, in their order.
    ///
    /// # Errors
    /// [`AuditError::TokenCount`] when the write holds more records than an
    /// `integer` counts.
    pub(crate) fn of(
        records: Vec<std::collections::BTreeSet<crate::system_log::search::SearchToken>>,
    ) -> Result<Self, AuditError> {
        let mut args = Self {
            count: i32::try_from(records.len()).map_err(AuditError::TokenCount)?,
            ..Self::default()
        };
        for (record, tokens) in (1..).zip(records) {
            args.extend(record, tokens);
        }
        Ok(args)
    }

    /// Adds `tokens` as those of the record at the 1-based position `record`.
    fn extend(
        &mut self,
        record: i32,
        tokens: impl IntoIterator<Item = crate::system_log::search::SearchToken>,
    ) {
        for token in tokens {
            self.records.push(record);
            self.shared
                .push(crate::system_log::store::AuditElement::shares(
                    token.parameter,
                ));
            self.parameters.push(token.parameter);
            self.systems.push(token.system);
            self.codes.push(token.code);
        }
    }

    /// [`Self::of`] the tokens `records` of `written`, each record whose tokens
    /// `known` knows resolved naming
    /// their `search_tokens` in place of the tokens, and each other record's
    /// tokens kept to be taught.
    ///
    /// # Errors
    /// As [`Self::of`].
    pub(crate) fn of_known(
        mut records: Vec<std::collections::BTreeSet<crate::system_log::search::SearchToken>>,
        written: &[AuditRecord],
        known: &super::known_tokens::KnownTokens,
    ) -> Result<Self, AuditError> {
        let requested = || written.iter().map(|record| record.event.names_request());
        let (epoch, held) = known.named(records.iter().zip(requested()));
        let mut taught = Vec::new();
        for (((record, tokens), named), requested) in
            (1..).zip(&mut records).zip(&held).zip(requested())
        {
            if named.is_some() {
                tokens.clear();
            } else if !tokens.is_empty() {
                taught.push((record, requested, tokens.clone()));
            }
        }
        let mut args = Self::of(records)?;
        args.epoch = held.iter().any(Option::is_some).then_some(epoch);
        args.known = held;
        args.taught = taught;
        Ok(args)
    }

    /// The tokens of every one of `runs` as one write, the records of each
    /// run numbered after those of the runs before it, with the tokens
    /// [`INSERT_BATCH`] adds for each of `records`, the records of all runs,
    /// that names its request: so each shared set is the one its run names.
    /// The tokens of `entries` and of their members follow, each as a record of
    /// its own.
    ///
    /// # Errors
    /// [`AuditError::TokenCount`] when the runs hold more records than an
    /// `integer` counts.
    pub(crate) fn joined(
        runs: &[Self],
        records: &[AuditRecord],
        entries: &[IntakeEntry],
    ) -> Result<Self, AuditError> {
        use crate::system_log::search::SearchToken;
        let mut args = Self::default();
        for run in runs {
            let offset = i64::from(args.count);
            for record in &run.records {
                args.records.push(
                    i32::try_from(offset + i64::from(*record)).map_err(AuditError::TokenCount)?,
                );
            }
            args.parameters.extend(run.parameters.iter().copied());
            args.systems.extend(run.systems.iter().cloned());
            args.codes.extend(run.codes.iter().cloned());
            args.shared.extend(run.shared.iter().copied());
            args.count =
                i32::try_from(offset + i64::from(run.count)).map_err(AuditError::TokenCount)?;
        }
        for (record, written) in (1..).zip(records) {
            if written.event.names_request() {
                args.extend(record, request_tokens());
            }
        }
        for tokens in entries.iter().flat_map(IntakeEntry::token_sets) {
            args.count =
                i32::try_from(i64::from(args.count) + 1).map_err(AuditError::TokenCount)?;
            args.extend(
                args.count,
                tokens.iter().map(|token| SearchToken {
                    parameter: token.parameter,
                    system: token.system.as_deref().map(str::to_owned),
                    code: token.code.as_deref().map(str::to_owned),
                }),
            );
        }
        Ok(args)
    }
}

/// The two search tokens of the request a document names, which
/// [`INSERT_BATCH`] adds for a record that carries `+`.
#[cfg(feature = "fhir")]
fn request_tokens() -> [crate::system_log::search::SearchToken; 2] {
    use crate::system_log::search::{IdentifierColumn, SearchToken};
    use ihe_atna::balp::REQUEST_ID;
    [
        SearchToken {
            parameter: super::AuditElement::EntityType.parameter(),
            system: Some(REQUEST_ID.system.into_owned()),
            code: Some(REQUEST_ID.code.into_owned()),
        },
        SearchToken {
            parameter: IdentifierColumn::RequestId.parameter(),
            system: None,
            code: None,
        },
    ]
}

#[cfg(all(test, feature = "fhir"))]
mod tests {
    use super::INSERT_BATCH;
    use crate::system_log::event::{AuditEvent, EventActionCode, EventOutcome, ObjectClass};
    use crate::system_log::fhir::{Facts, search_facts};
    use crate::system_log::message::AuditContext;
    use crate::system_log::search::fact_tokens;
    use crate::system_log::store::AuditElement;

    /// The two tokens the statement adds for a record that names its request are
    /// those its document has beside the ones the writer sends.
    #[test]
    fn the_statement_adds_the_tokens_of_the_request() {
        let mut event = AuditEvent::new(
            EventActionCode::Read,
            ObjectClass::Demographic,
            EventOutcome::Success,
        );
        event.request_id = Some("req-7".to_owned());
        assert!(event.names_request());
        let read = |facts| {
            let facts = search_facts(&event, &AuditContext::default(), None, facts);
            fact_tokens(facts.expect("the facts of a record that renders"), &event)
        };
        let whole = read(Facts::Whole);
        let sent = read(Facts::BesideRequest);
        let added: std::collections::BTreeSet<_> = whole.difference(&sent).cloned().collect();
        assert_eq!(added, super::request_tokens().into());
        for token in added {
            assert!(AuditElement::shares(token.parameter));
            for text in [
                Some(token.parameter),
                token.system.as_deref(),
                token.code.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                assert!(INSERT_BATCH.contains(&format!("'{text}'::text")), "{text}");
            }
        }
    }
}

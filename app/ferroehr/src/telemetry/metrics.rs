// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! FerroEHR's own instruments, on the one meter provider of
//! `ferrohealth-telemetry`.
//!
//! **No openEHR spec governs metrics — our own design/extension.**
//!
//! # Naming
//!
//! Instrument names carry NO Prometheus suffix, and units are declared instead:
//! the exporter derives `_total` for a counter and `_seconds`/`_bytes` from the
//! unit, per the `OpenTelemetry`-to-Prometheus conventions. Writing
//! `auth_failures_total` here would render `auth_failures_total_total`.
//!
//! The `OpenTelemetry` metrics API and SDK are Stable upstream — a firmer
//! footing than the trace path this server already depends on, which is Beta
//! (<https://github.com/open-telemetry/opentelemetry-rust>).

use std::sync::OnceLock;

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter};

use crate::telemetry::build_info::BuildInfo;

/// The instrumentation scope every instrument is created under.
pub const SCOPE: &str = "ferroehr";

// ── Instrument names (no Prometheus suffix — the exporter adds it) ───────────

/// Authentication failures (`mechanism`, `reason`).
pub const AUTH_FAILURES: &str = "auth_failures";
/// Login-binding refusals (`issuer`, `outcome`).
pub const BINDING_REFUSALS: &str = "binding_refusals";
/// Database pool connections (`state`), sampled as a gauge.
pub const DB_POOL_CONNECTIONS: &str = "db_pool_connections";
/// The database's buffer hits and reads (`pool`, `kind`), sampled as a gauge
/// from `pg_stat_database`.
pub const DB_BUFFER_BLOCKS: &str = "db_buffer_blocks";
/// Database connection-acquire latency.
pub const DB_POOL_ACQUIRE_DURATION: &str = "db_pool_acquire_duration";
/// How long a request held each pooled connection it checked out (#5774).
pub const DB_POOL_HOLD_DURATION: &str = "db_pool_hold_duration";
/// Requests that asked a pool for a second connection while they held one of
/// it (#5879).
pub const DB_POOL_NESTED_ACQUIRES: &str = "db_pool_nested_acquires";
/// Service transactions (`outcome`).
pub const DB_TRANSACTIONS: &str = "db_transactions";
/// AQL queries (`outcome`).
pub const AQL_QUERIES: &str = "aql_queries";
/// AQL query phase latency (`phase`).
pub const AQL_QUERY_DURATION: &str = "aql_query_duration";
/// AQL plan-cache events (`event`).
pub const AQL_PLAN_CACHE_EVENTS: &str = "aql_plan_cache_events";
/// AQL statements that found an access copy older than the store (`copy`,
/// `outcome`).
pub const AQL_STALE_ACCESS: &str = "aql_stale_access";
/// Committed compositions (`change_type`, the numeric openEHR audit group code).
pub const COMPOSITIONS_COMMITTED: &str = "compositions_committed";
/// Validation failures (`pass`).
pub const VALIDATION_FAILURES: &str = "validation_failures";
/// Version-signature verification failures (`verdict`).
pub const VERSION_SIGNATURE_INVALID: &str = "version_signature_invalid";
/// `WebTemplate` cache events (`event`).
pub const WEBTEMPLATE_CACHE_EVENTS: &str = "webtemplate_cache_events";
/// ATNA audit records written to the intake before their response.
pub const ATNA_AUDIT_EMITTED: &str = "atna_audit_emitted";
/// ATNA audit records that could not be written, whose access was refused.
pub const ATNA_AUDIT_REJECTED: &str = "atna_audit_rejected";
/// SCIM deactivations and deletions refused past `max_deactivations`.
pub const SCIM_DEACTIVATIONS_REFUSED: &str = "scim_deactivations_refused";
/// ATNA audit records that failed to serialize.
pub const ATNA_AUDIT_SERIALIZE_FAILED: &str = "atna_audit_serialize_failed";
/// ATNA audit records delivered to a sink (`sink`).
pub const ATNA_AUDIT_SENT: &str = "atna_audit_sent";
/// ATNA audit deliveries that failed (`sink`).
pub const ATNA_AUDIT_SEND_FAILED: &str = "atna_audit_send_failed";
/// ATNA audit records reaped by retention.
pub const ATNA_AUDIT_REAPED: &str = "atna_audit_reaped";
/// Findings of the scheduled audit hash-chain verification (`kind`).
pub const ATNA_AUDIT_CHAIN_FINDINGS: &str = "atna_audit_chain_findings";
/// Images a read asked for that the object store has lost.
pub const MULTIMEDIA_IMAGES_LOST: &str = "multimedia_images_lost";
/// ATNA audit records a sink parked (`sink`, `reason`).
pub const ATNA_AUDIT_PARKED: &str = "atna_audit_parked";
/// Refusal records the system log could not take (`kind`).
pub const ATNA_AUDIT_REFUSALS_UNWRITTEN: &str = "atna_audit_refusals_unwritten";
/// Refused ITI-93 messages still to retry or settle, sampled as a gauge.
pub const PMIR_MESSAGES_REFUSED: &str = "pmir_messages_refused";
/// Announcements the PMIR feed made no `PERSON` for, since theirs was erased here.
pub const PMIR_PERSONS_NOT_MADE: &str = "pmir_persons_not_made";
/// Undone merges a person still has to look at, sampled as a gauge.
pub const PMIR_UNDONE_MERGES_OPEN: &str = "pmir_undone_merges_open";
/// The records whose pseudonym was in question that wait for a person (#8840).
pub const PMIR_RECORDS_IN_DOUBT: &str = "pmir_records_in_doubt";
/// The numbers the Registry states for more than one patient (#8857).
pub const PMIR_NUMBERS_OF_TWO: &str = "pmir_numbers_of_two";
/// The patients the Registry is still to be asked about, who else has their numbers (#8863).
pub const PMIR_NUMBERS_TO_ASK: &str = "pmir_numbers_to_ask";
/// For how long the first of [`PMIR_NUMBERS_TO_ASK`] waits, 0 without one.
pub const PMIR_NUMBERS_TO_ASK_AGE: &str = "pmir_numbers_to_ask_age";
/// The merges and pseudonyms that wait for an administrator (#8867).
pub const PMIR_WAITING: &str = "pmir_waiting";
/// The label of [`PMIR_RECORDS_IN_DOUBT`] that says whether the record stays open while
/// another patient it can be of has a restriction in force.
pub const OTHER_PATIENT_RESTRICTED: &str = "other_patient_restricted";
/// For how long the PMIR feed may have missed changes, 0 while it is whole,
/// sampled as a gauge.
pub const PMIR_FEED_BEHIND: &str = "pmir_feed_behind";
/// Erased EHRs a replay after a restore holds for a person to decide on, sampled as a gauge.
pub const WITHDRAWALS_HELD: &str = "withdrawals_held";
/// Whether the journal of withdrawals takes no act, 1 or 0 (`store`), sampled as a gauge.
pub const WITHDRAWAL_JOURNAL_UNWRITABLE: &str = "withdrawal_journal_unwritable";
/// Acts in force that wait for their line in the journal of withdrawals (`store`),
/// sampled as a gauge.
pub const WITHDRAWAL_JOURNAL_WAITING: &str = "withdrawal_journal_waiting";
/// Process start time, unix seconds.
pub const PROCESS_START_TIME: &str = "process_start_time";
/// Build identity, always `1`, carrying `version`/`git_sha`/`rm_version`.
pub const BUILD_INFO: &str = "ferroehr_build_info";
/// Tokio worker threads.
pub const TOKIO_WORKERS: &str = "tokio_workers";
/// Tokio global queue depth.
pub const TOKIO_GLOBAL_QUEUE_DEPTH: &str = "tokio_global_queue_depth";
/// Tokio alive tasks.
pub const TOKIO_ALIVE_TASKS: &str = "tokio_alive_tasks";
/// Process resident set size (unit: bytes — the exporter appends `_bytes`,
/// yielding the standard Prometheus `process_resident_memory_bytes`).
pub const PROCESS_RESIDENT_MEMORY: &str = "process_resident_memory";

// ── Bucket ladders ───────────────────────────────────────────────────────────

/// DB connection-acquire duration: 100 µs … 1 s.
pub const DB_ACQUIRE_BUCKETS: &[f64] = &[
    0.0001, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0,
];
/// How long a request holds a connection: 100 µs … 60 s, the statement
/// timeout's reach.
pub const DB_HOLD_BUCKETS: &[f64] = &[
    0.0001, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5,
    10.0, 60.0,
];
/// AQL query duration: 1 ms … 30 s.
pub const AQL_DURATION_BUCKETS: &[f64] = &[
    0.001, 0.005, 0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
];

/// Every histogram and its bucket ladder, in one place.
///
/// Each instrument carries its ladder as explicit bucket boundaries rather
/// than the default ones: `OTel`'s defaults are not ours, and a silently
/// re-bucketed latency histogram invalidates every dashboard and alert built
/// on it.
#[must_use]
pub fn histogram_views() -> Vec<(&'static str, &'static [f64])> {
    vec![
        (DB_POOL_ACQUIRE_DURATION, DB_ACQUIRE_BUCKETS),
        (DB_POOL_HOLD_DURATION, DB_HOLD_BUCKETS),
        (AQL_QUERY_DURATION, AQL_DURATION_BUCKETS),
    ]
}

/// A latency histogram in seconds over `ladder`.
fn seconds(
    meter: &Meter,
    name: &'static str,
    description: &'static str,
    ladder: &[f64],
) -> Histogram<f64> {
    meter
        .f64_histogram(name)
        .with_description(description)
        .with_unit("s")
        .with_boundaries(ladder.to_vec())
        .build()
}

/// The instruments, built once and reachable from every emitting site.
#[derive(Debug)]
pub struct Metrics {
    /// Authentication failures.
    pub auth_failures: Counter<u64>,
    /// Login-binding refusals by issuer and outcome.
    pub binding_refusals: Counter<u64>,
    /// Database connection-acquire latency, seconds.
    pub db_pool_acquire_duration: Histogram<f64>,
    /// How long a request held each pooled connection, seconds.
    pub db_pool_hold_duration: Histogram<f64>,
    /// Requests that asked a pool for a second connection while they held one.
    pub db_pool_nested_acquires: Counter<u64>,
    /// Service transactions by outcome.
    pub db_transactions: Counter<u64>,
    /// AQL queries by outcome.
    pub aql_queries: Counter<u64>,
    /// AQL query phase latency, seconds.
    pub aql_query_duration: Histogram<f64>,
    /// AQL plan-cache events.
    pub aql_plan_cache_events: Counter<u64>,
    /// AQL statements that found a stale access copy, by copy and outcome.
    pub aql_stale_access: Counter<u64>,
    /// Committed compositions.
    pub compositions_committed: Counter<u64>,
    /// Validation failures by pass.
    pub validation_failures: Counter<u64>,
    /// Version-signature verification failures.
    pub version_signature_invalid: Counter<u64>,
    /// `WebTemplate` cache events.
    pub webtemplate_cache_events: Counter<u64>,
    /// ATNA audit records written to the intake before their response.
    pub atna_audit_emitted: Counter<u64>,
    /// ATNA audit records that could not be written, whose access was refused.
    pub atna_audit_rejected: Counter<u64>,
    /// SCIM deactivations and deletions refused past `max_deactivations`.
    pub scim_deactivations_refused: Counter<u64>,
    /// ATNA audit records that failed to serialize.
    pub atna_audit_serialize_failed: Counter<u64>,
    /// ATNA audit records delivered to a sink.
    pub atna_audit_sent: Counter<u64>,
    /// ATNA audit deliveries that failed.
    pub atna_audit_send_failed: Counter<u64>,
    /// ATNA audit records reaped by retention.
    pub atna_audit_reaped: Counter<u64>,
    /// Findings of the scheduled audit hash-chain verification.
    pub atna_audit_chain_findings: Counter<u64>,
    /// Images a read asked for that the object store has lost.
    pub multimedia_images_lost: Counter<u64>,
    /// ATNA audit records a sink parked.
    pub atna_audit_parked: Counter<u64>,
    /// Refusal records the system log could not take.
    pub atna_audit_refusals_unwritten: Counter<u64>,
    /// Refused ITI-93 messages still to retry or settle.
    pub pmir_messages_refused: Gauge<u64>,
    /// Announcements the PMIR feed made no `PERSON` for, since theirs was erased here.
    pub pmir_persons_not_made: Counter<u64>,
    /// Undone merges a person still has to look at.
    pub pmir_undone_merges_open: Gauge<u64>,
    /// The records whose pseudonym was in question that wait for a person.
    pub pmir_records_in_doubt: Gauge<u64>,
    /// The numbers the Registry states for more than one patient.
    pub pmir_numbers_of_two: Gauge<u64>,
    /// The patients the Registry is still to be asked about, who else has their numbers.
    pub pmir_numbers_to_ask: Gauge<u64>,
    /// For how long the first of them waits, 0 without one.
    pub pmir_numbers_to_ask_age: Gauge<u64>,
    /// The merges and pseudonyms that wait for an administrator.
    pub pmir_waiting: Gauge<u64>,
    /// For how long the PMIR feed may have missed changes, 0 while it is whole.
    pub pmir_feed_behind: Gauge<u64>,
    /// Erased EHRs a replay after a restore holds for a person to decide on.
    pub withdrawals_held: Gauge<u64>,
    /// Whether the journal of withdrawals takes no act, 1 or 0.
    pub withdrawal_journal_unwritable: Gauge<u64>,
    /// Acts in force that wait for their line in the journal of withdrawals.
    pub withdrawal_journal_waiting: Gauge<u64>,
}

impl Metrics {
    /// Create every instrument on `meter`.
    #[must_use]
    #[expect(
        clippy::too_many_lines,
        reason = "one flat struct literal of every instrument, so an omission is visible in one \
                  place; it grows by four lines with each instrument"
    )]
    pub fn new(meter: &Meter) -> Self {
        Self {
            auth_failures: meter
                .u64_counter(AUTH_FAILURES)
                .with_description("Authentication failures by mechanism and reason")
                .build(),
            binding_refusals: meter
                .u64_counter(BINDING_REFUSALS)
                .with_description("Login-binding refusals by issuer and outcome")
                .build(),
            db_pool_acquire_duration: seconds(
                meter,
                DB_POOL_ACQUIRE_DURATION,
                "Database connection acquire latency",
                DB_ACQUIRE_BUCKETS,
            ),
            db_pool_hold_duration: seconds(
                meter,
                DB_POOL_HOLD_DURATION,
                "How long a request held each pooled connection, from its checkout \
                 to the handler's answer",
                DB_HOLD_BUCKETS,
            ),
            db_pool_nested_acquires: meter
                .u64_counter(DB_POOL_NESTED_ACQUIRES)
                .with_description(
                    "Requests that asked a pool for a second connection while they held one of it",
                )
                .build(),
            db_transactions: meter
                .u64_counter(DB_TRANSACTIONS)
                .with_description("Service transactions by outcome")
                .build(),
            aql_queries: meter
                .u64_counter(AQL_QUERIES)
                .with_description("AQL queries by outcome")
                .build(),
            aql_query_duration: meter
                .f64_histogram(AQL_QUERY_DURATION)
                .with_description("AQL query phase latency")
                .with_unit("s")
                .with_boundaries(AQL_DURATION_BUCKETS.to_vec())
                .build(),
            aql_stale_access: meter
                .u64_counter(AQL_STALE_ACCESS)
                .with_description(
                    "AQL statements judged on an access copy older than the store, by copy \
                     and outcome",
                )
                .build(),
            aql_plan_cache_events: meter
                .u64_counter(AQL_PLAN_CACHE_EVENTS)
                .with_description("AQL plan-cache events by result")
                .build(),
            compositions_committed: meter
                .u64_counter(COMPOSITIONS_COMMITTED)
                .with_description("Committed compositions by openEHR audit change type")
                .build(),
            validation_failures: meter
                .u64_counter(VALIDATION_FAILURES)
                .with_description("Validation failures by pass")
                .build(),
            version_signature_invalid: meter
                .u64_counter(VERSION_SIGNATURE_INVALID)
                .with_description("Version-signature verification failures by verdict")
                .build(),
            webtemplate_cache_events: meter
                .u64_counter(WEBTEMPLATE_CACHE_EVENTS)
                .with_description("WebTemplate cache events")
                .build(),
            atna_audit_emitted: meter
                .u64_counter(ATNA_AUDIT_EMITTED)
                .with_description("ATNA audit records written to the intake before their response")
                .build(),
            atna_audit_rejected: meter
                .u64_counter(ATNA_AUDIT_REJECTED)
                .with_description(
                    "ATNA audit records that could not be written, whose access was refused",
                )
                .build(),
            scim_deactivations_refused: meter
                .u64_counter(SCIM_DEACTIVATIONS_REFUSED)
                .with_description("SCIM deactivations and deletions refused past max_deactivations")
                .build(),
            atna_audit_serialize_failed: meter
                .u64_counter(ATNA_AUDIT_SERIALIZE_FAILED)
                .with_description("ATNA audit records that failed to serialize")
                .build(),
            atna_audit_sent: meter
                .u64_counter(ATNA_AUDIT_SENT)
                .with_description("ATNA audit records delivered to a sink")
                .build(),
            atna_audit_send_failed: meter
                .u64_counter(ATNA_AUDIT_SEND_FAILED)
                .with_description("ATNA audit deliveries that failed")
                .build(),
            atna_audit_reaped: meter
                .u64_counter(ATNA_AUDIT_REAPED)
                .with_description("ATNA audit records reaped by retention")
                .build(),
            atna_audit_chain_findings: meter
                .u64_counter(ATNA_AUDIT_CHAIN_FINDINGS)
                .with_description(
                    "Findings of the scheduled audit hash-chain verification \
                     (kind = damage | unverifiable)",
                )
                .build(),
            multimedia_images_lost: meter
                .u64_counter(MULTIMEDIA_IMAGES_LOST)
                .with_description("Images a read asked for that the object store has lost")
                .build(),
            atna_audit_parked: meter
                .u64_counter(ATNA_AUDIT_PARKED)
                .with_description(
                    "ATNA audit records a sink parked, by sink and reason \
                     (unrenderable | refused)",
                )
                .build(),
            atna_audit_refusals_unwritten: meter
                .u64_counter(ATNA_AUDIT_REFUSALS_UNWRITTEN)
                .with_description("Refusal records the system log could not take, by kind")
                .build(),
            pmir_messages_refused: meter
                .u64_gauge(PMIR_MESSAGES_REFUSED)
                .with_description("Refused ITI-93 messages still to retry or settle")
                .build(),
            pmir_persons_not_made: meter
                .u64_counter(PMIR_PERSONS_NOT_MADE)
                .with_description("Announcements of a patient whose PERSON was erased")
                .build(),
            pmir_undone_merges_open: meter
                .u64_gauge(PMIR_UNDONE_MERGES_OPEN)
                .with_description("Undone merges a person still has to look at")
                .build(),
            pmir_records_in_doubt: meter
                .u64_gauge(PMIR_RECORDS_IN_DOUBT)
                .with_description("Records whose pseudonym was in question that wait for a person")
                .build(),
            pmir_numbers_of_two: meter
                .u64_gauge(PMIR_NUMBERS_OF_TWO)
                .with_description("Numbers the patient index states for more than one patient")
                .build(),
            pmir_numbers_to_ask: meter
                .u64_gauge(PMIR_NUMBERS_TO_ASK)
                .with_description("Patients the patient index is still to be asked about")
                .build(),
            pmir_numbers_to_ask_age: meter
                .u64_gauge(PMIR_NUMBERS_TO_ASK_AGE)
                .with_unit("s")
                .with_description(
                    "Seconds the longest waiting patient the patient index is asked about waits",
                )
                .build(),
            pmir_waiting: meter
                .u64_gauge(PMIR_WAITING)
                .with_description("Merges and pseudonyms of the feed that wait for approval")
                .build(),
            pmir_feed_behind: meter
                .u64_gauge(PMIR_FEED_BEHIND)
                .with_unit("s")
                .with_description(
                    "Seconds since when the patient identity feed may miss changes, 0 while whole",
                )
                .build(),
            withdrawals_held: meter
                .u64_gauge(WITHDRAWALS_HELD)
                .with_description("Erased EHRs held after a restore until a person decided")
                .build(),
            withdrawal_journal_unwritable: meter
                .u64_gauge(WITHDRAWAL_JOURNAL_UNWRITABLE)
                .with_description("1 while the journal of withdrawals takes no act, by store")
                .build(),
            withdrawal_journal_waiting: meter
                .u64_gauge(WITHDRAWAL_JOURNAL_WAITING)
                .with_description("Acts in force that the journal does not hold yet, by store")
                .build(),
        }
    }
}

/// The process-wide instruments.
static METRICS: OnceLock<Metrics> = OnceLock::new();

/// The instruments.
///
/// Infallible on purpose: before [`init`] runs, this builds them on the global
/// no-op meter, so every recording site is a plain `metrics().x.add(..)` with
/// no `Option` dance and no chance that a metric is worth a panic. A test
/// binary that never initialises telemetry records into the void, which is the
/// correct behaviour there.
#[must_use]
pub fn metrics() -> &'static Metrics {
    METRICS.get_or_init(|| Metrics::new(&opentelemetry::global::meter(SCOPE)))
}

/// Install the instruments for the process.
///
/// # Errors
/// Never fails; returns the existing set if called twice, so a second call in a
/// test binary is harmless.
pub fn init(meter: &Meter) -> &'static Metrics {
    METRICS.get_or_init(|| Metrics::new(meter))
}

/// Record the always-`1` build-identity gauge and the process start time.
pub fn register_static_gauges(meter: &Meter, build: &BuildInfo) {
    let labels = [
        KeyValue::new("version", build.version),
        KeyValue::new("git_sha", build.git_sha),
        KeyValue::new("rm_version", build.spec.rm),
    ];
    let _build_info = meter
        .u64_observable_gauge(BUILD_INFO)
        .with_description("Build identity; always 1, carrying the identity as labels")
        .with_callback(move |observer| observer.observe(1, &labels))
        .build();

    // Wall clock comes from jiff, the workspace's one pinned time library
    // (`std::time::SystemTime::now` is a disallowed method); `as_duration` is
    // the signed span since the Unix epoch, so no fallible `duration_since`.
    let start = jiff::Timestamp::now().as_duration().as_secs_f64();
    let _start_time = meter
        .f64_observable_gauge(PROCESS_START_TIME)
        .with_description("Process start time")
        .with_unit("s")
        .with_callback(move |observer| observer.observe(start, &[]))
        .build();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A provider built exactly as the server builds it, with no export.
    fn provider() -> ferrohealth_telemetry::telemetry::Telemetry {
        ferrohealth_telemetry::telemetry::Telemetry::new(
            &ferrohealth_telemetry::section::TelemetrySection::default(),
            ferrohealth_telemetry::telemetry::Service::new(super::super::SERVICE, "test"),
        )
        .expect("the Prometheus reader should build")
    }

    /// No instrument name may carry a Prometheus suffix: the exporter derives
    /// `_total` from the instrument kind and `_seconds`/`_bytes` from the unit,
    /// so a manual suffix here renders `auth_failures_total_total`.
    #[test]
    fn instrument_names_carry_no_prometheus_suffix() {
        let names = [
            AUTH_FAILURES,
            BINDING_REFUSALS,
            DB_POOL_CONNECTIONS,
            DB_BUFFER_BLOCKS,
            DB_POOL_ACQUIRE_DURATION,
            DB_POOL_HOLD_DURATION,
            DB_POOL_NESTED_ACQUIRES,
            DB_TRANSACTIONS,
            AQL_QUERIES,
            AQL_QUERY_DURATION,
            AQL_PLAN_CACHE_EVENTS,
            AQL_STALE_ACCESS,
            COMPOSITIONS_COMMITTED,
            VALIDATION_FAILURES,
            VERSION_SIGNATURE_INVALID,
            WEBTEMPLATE_CACHE_EVENTS,
            ATNA_AUDIT_EMITTED,
            ATNA_AUDIT_SENT,
            ATNA_AUDIT_REFUSALS_UNWRITTEN,
            PMIR_MESSAGES_REFUSED,
            PMIR_PERSONS_NOT_MADE,
            PMIR_UNDONE_MERGES_OPEN,
            PMIR_FEED_BEHIND,
            WITHDRAWALS_HELD,
            PROCESS_START_TIME,
            TOKIO_WORKERS,
            TOKIO_GLOBAL_QUEUE_DEPTH,
            TOKIO_ALIVE_TASKS,
            PROCESS_RESIDENT_MEMORY,
        ];
        for name in names {
            for suffix in ["_total", "_seconds", "_bytes"] {
                assert!(
                    !name.ends_with(suffix),
                    "{name} ends with {suffix}; the exporter adds it — drop it and set a unit"
                );
            }
        }
    }

    /// Every histogram instrument has an explicit bucket ladder. `OTel`'s default
    /// boundaries are not ours, and a silently re-bucketed latency histogram
    /// invalidates every dashboard built on it.
    #[test]
    fn every_histogram_has_an_explicit_bucket_ladder() {
        let with_views: Vec<&str> = histogram_views().iter().map(|(name, _)| *name).collect();
        for name in [
            DB_POOL_ACQUIRE_DURATION,
            DB_POOL_HOLD_DURATION,
            AQL_QUERY_DURATION,
        ] {
            assert!(
                with_views.contains(&name),
                "histogram {name} has no bucket view — it would take OTel's defaults"
            );
        }
    }

    /// The viewer's headline tiles and metric deep links, as the pairs
    /// `(instrument name, the name the Prometheus exporter renders it under)`.
    ///
    /// The viewer reads the rendered view over `/management/metrics`, so the
    /// right-hand column is the wire contract; it cannot import a constant from
    /// here (the viewer never depends on this crate).
    const VIEWER_RENDERED_NAMES: [(&str, &str); 3] = [
        (COMPOSITIONS_COMMITTED, "compositions_committed_total"),
        (AQL_QUERIES, "aql_queries_total"),
        (DB_POOL_CONNECTIONS, "db_pool_connections"),
    ];

    /// Pins the exporter-derived name of every instrument the viewer
    /// names as a literal.
    ///
    /// The viewer's `HEADLINE_METRICS` (and its `/operations?metric=…` deep
    /// links) speak the exporter's rendered name space — `_total` is derived
    /// from the counter kind, not written on the instrument — and the two name
    /// spaces meet only here: a renamed instrument or a changed derivation would
    /// otherwise degrade a viewer tile to an em-dash in silence.
    #[test]
    fn exporter_renders_the_viewer_metric_names() {
        let telemetry = provider();
        let meter = telemetry.meter(SCOPE);
        let instruments = Metrics::new(&meter);
        let pool = crate::telemetry::samplers::pool_gauge(&meter);

        // A family reaches the exposition only once it carries a measurement.
        instruments.db_pool_acquire_duration.record(0.0002, &[]);
        instruments
            .compositions_committed
            .add(1, &[KeyValue::new("change_type", "249")]);
        instruments
            .aql_queries
            .add(1, &[KeyValue::new("outcome", "ok")]);
        pool.record(2, &[KeyValue::new("state", "idle")]);
        pool.record(1, &[KeyValue::new("state", "in_use")]);

        let rendered = telemetry
            .render_prometheus()
            .expect("the exposition should encode");
        for (instrument, exported) in VIEWER_RENDERED_NAMES {
            assert!(
                exported.starts_with(instrument),
                "{exported} is not {instrument} plus an exporter-derived suffix"
            );
            assert!(
                rendered.contains(&format!("# TYPE {exported} ")),
                "the exporter renders no family named {exported} (instrument \
                 {instrument}); the viewer's HEADLINE_METRICS and metric deep \
                 links consume these rendered spellings verbatim, so a tile \
                 would silently degrade to an em-dash: {rendered}"
            );
            assert!(
                rendered
                    .lines()
                    .any(|line| line.starts_with(&format!("{exported}{{"))),
                "the exporter renders no sample line for {exported}: {rendered}"
            );
        }
        assert!(
            rendered.contains("db_pool_acquire_duration_seconds_bucket{le=\"0.0001\"}"),
            "the acquire histogram carries its own ladder, not the default one: {rendered}"
        );
    }

    /// The buffer counters render as one gauge family under the name the
    /// shipped Grafana dashboard queries, with each `kind` a sample.
    #[test]
    fn the_buffer_gauge_renders_its_hits_and_reads() {
        let telemetry = provider();
        let meter = telemetry.meter(SCOPE);
        let _instruments = Metrics::new(&meter);
        let buffers = crate::telemetry::samplers::buffer_gauge(&meter);
        buffers.record(990, &[KeyValue::new("kind", "hit")]);
        buffers.record(10, &[KeyValue::new("kind", "read")]);

        let rendered = telemetry
            .render_prometheus()
            .expect("the exposition should encode");
        assert!(
            rendered.contains("# TYPE db_buffer_blocks gauge"),
            "db_buffer_blocks renders as a gauge: {rendered}"
        );
        for (kind, value) in [("hit", "990"), ("read", "10")] {
            assert!(
                rendered
                    .lines()
                    .any(|line| line.starts_with("db_buffer_blocks{")
                        && line.contains(&format!("kind=\"{kind}\""))
                        && line.ends_with(&format!(" {value}"))),
                "db_buffer_blocks carries kind={kind} at {value}: {rendered}"
            );
        }
    }

    /// One instrument, one kind.
    ///
    /// `db_pool_connections` is created solely by the sampler, as a gauge. A
    /// second instrument of a different kind under the same name on the same
    /// meter is an `OpenTelemetry` duplicate-instrument conflict, and the pull
    /// surface would then expose whichever stream won — the viewer's
    /// `db_pool_connections{state="in_use"}` tile reads that family verbatim.
    #[test]
    fn the_pool_gauge_is_the_only_db_pool_connections_stream() {
        let telemetry = provider();
        let meter = telemetry.meter(SCOPE);
        // The whole shipped instrument set plus the sampler's gauge, on one
        // meter, exactly as the server creates them.
        let _instruments = Metrics::new(&meter);
        let pool = crate::telemetry::samplers::pool_gauge(&meter);
        pool.record(2, &[KeyValue::new("state", "idle")]);
        pool.record(1, &[KeyValue::new("state", "in_use")]);

        let rendered = telemetry
            .render_prometheus()
            .expect("the exposition should encode");
        assert_eq!(
            rendered.matches("# TYPE db_pool_connections ").count(),
            1,
            "db_pool_connections must render as exactly one family: {rendered}"
        );
        assert!(
            rendered.contains("# TYPE db_pool_connections gauge"),
            "db_pool_connections must render as a gauge: {rendered}"
        );
        for state in ["idle", "in_use"] {
            let label = format!("state=\"{state}\"");
            assert!(
                rendered.lines().any(|line| {
                    line.starts_with("db_pool_connections{") && line.contains(&label)
                }),
                "db_pool_connections carries no {label} sample: {rendered}"
            );
        }

        // A second instrument kind under this name folds its stream into the
        // same family, so one label set renders twice — which Prometheus
        // rejects as a duplicate sample, losing the whole scrape.
        let mut label_sets: Vec<&str> = rendered
            .lines()
            .filter(|line| line.starts_with("db_pool_connections{"))
            .filter_map(|line| line.split_once('}').map(|(labels, _)| labels))
            .collect();
        let emitted = label_sets.len();
        label_sets.sort_unstable();
        label_sets.dedup();
        assert_eq!(
            label_sets.len(),
            emitted,
            "db_pool_connections renders a label set more than once: {rendered}"
        );
    }

    /// The bucket ladders must be sorted and free of duplicates, or the
    /// exporter's cumulative buckets are nonsense.
    #[test]
    fn bucket_ladders_are_sorted_and_unique() {
        for (name, buckets) in histogram_views() {
            let mut sorted = buckets.to_vec();
            sorted.sort_by(f64::total_cmp);
            sorted.dedup();
            assert_eq!(
                sorted.len(),
                buckets.len(),
                "{name} has duplicate bucket boundaries"
            );
            assert!(
                sorted.iter().eq(buckets.iter()),
                "{name} bucket boundaries are not ascending"
            );
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Audit configuration ([`AuditConfig`]) — the `[audit]` section of the one
//! config tree ([`crate::config::FerroEhrConfig`]); no loader of its own.
//!
//! No openEHR spec governs configuration — our own design. The tree is
//! sink-structured: the shared event settings at the root, one sub-table per
//! sink: `[audit.store]` (the local Audit Record Repository every record is
//! written to before its access is reported, always on), `[audit.syslog]` (the classic
//! IHE ITI-20 DICOM-over-syslog feed, opt-in), `[audit.fhir_feed]` (the
//! RESTful-ATNA ITI-20 ATX:FHIR Feed, opt-in). Auditing itself is **on by
//! default** with only the local store active: compliance out of the box,
//! nothing leaves the node.

use ferrohealth_config::units::Duration;
use ferrohealth_secret::secret_url::SecretUrl;
use ferrohealth_smart::config::endpoint::EndpointSection;
use serde::{Deserialize, Serialize};

use ferrohealth_config::tls::TlsClientSection;

/// The local Audit Record Repository (`[audit.store]`): the PG-backed store
/// ([`crate::system_log::store`]) every record is written to before its
/// access is reported, always on while auditing is.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct StoreConfig {
    /// The time between two scheduled verifications of the store's hash chain
    /// (`FERROEHR__AUDIT__STORE__VERIFY_INTERVAL`); `"0s"` turns the schedule
    /// off. Default one hour.
    ///
    /// A run verifies the windows sealed since the newest window an earlier
    /// run found intact, in steps that each move that cursor, so its cost
    /// follows the records sealed since; a finding is logged at `ERROR`,
    /// counted and reported by the `audit_chain` health indicator
    /// (`docs/law/eu/cra/text.html Annex I Part I(2)(f)`: "report on
    /// corruptions").
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub verify_interval: Duration,
    /// The time between two scheduled full passes over the hash chain
    /// (`FERROEHR__AUDIT__STORE__FULL_VERIFY_INTERVAL`), which also recompute
    /// the windows before the cursor; `"0s"` leaves the full pass to
    /// `ferroehr audit-chain verify` on demand. Default one week.
    /// A run that found damage is always followed by a full pass.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub full_verify_interval: Duration,
    /// How long a record may wait past its chain's verification cursor
    /// before the `audit_chain` health indicator reads `DEGRADED`
    /// (`FERROEHR__AUDIT__STORE__MAX_VERIFY_LAG`); `"0s"` reports the lag
    /// only as the `audit_chain_verification_lag` and
    /// `audit_chain_unverified_age` metrics. Default four hours. Set it above
    /// `verify_interval`, since the cursor stays where a run left it until
    /// the next run.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub max_verify_lag: Duration,
    /// How long the gathered access-log writer waits for more requests'
    /// entries after the first before it writes them in one statement
    /// (`FERROEHR__AUDIT__STORE__GATHER_WINDOW`), at most `"1ms"`; `"0s"`
    /// writes what waits at once. A longer window puts more entries in each
    /// statement, which costs the store less per entry, and adds up to the
    /// window to each request that writes an entry. Default `"0s"`.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub gather_window: Duration,
    /// How many gathered access-log writes may be in flight at once, each on
    /// a connection of the audit pool (`FERROEHR__AUDIT__STORE__GATHER_WRITERS`),
    /// from 1 to 8, under `read_durability = "before_answer"`, where a request
    /// waits for the flush of the write its entries ride in. Under
    /// `"after_answer"` one writer writes, since no request waits for a
    /// flush. Default 2.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub gather_writers: u16,
    /// When an access record that commits with no write of its own (a read,
    /// a search, a refusal) is durable (`FERROEHR__AUDIT__STORE__READ_DURABILITY`):
    /// `after_answer` answers once it is committed and flushes it right after,
    /// one flush for every record answered meanwhile, keeping the record to
    /// write again after a database crash and writing a gap entry when a
    /// crash stopped `FerroEHR` too; `before_answer` answers once its commit
    /// is flushed. A record that commits with a write is always durable
    /// before the answer. Default `after_answer` (Regulation (EU) 2025/327
    /// states no timing, #7674).
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub read_durability: ReadDurability,
}

/// When an access record that commits with no write of its own is durable
/// (`[audit.store] read_durability`). No specification governs it: our own
/// design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReadDurability {
    /// The answer waits for the record's commit to be flushed
    /// (`synchronous_commit = on`).
    BeforeAnswer,
    /// The answer waits for the record's commit (`synchronous_commit = off`,
    /// `PostgreSQL` docs §28.4 Asynchronous Commit); the read lane flushes
    /// it right after, with every record answered meanwhile.
    #[default]
    AfterAnswer,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            // One hour: a run recomputes only the records written since the
            // last one, so the hour bounds how long damage to them goes
            // unreported; a week bounds it for older records.
            verify_interval: Duration::from_hours(1),
            full_verify_interval: Duration::from_days(7),
            // Four hours: a record waits up to one interval for the next run,
            // so this allows three runs that did not reach the head.
            max_verify_lag: Duration::from_hours(4),
            // No wait: a window is set from measurement on the deployment's
            // own load (#6242).
            gather_window: Duration::ZERO,
            // Two, so one slow flush of the write-ahead log never holds every
            // request, and each write still gathers several requests (#6058).
            gather_writers: 2,
            read_durability: ReadDurability::AfterAnswer,
        }
    }
}

/// How long the access log and the local store keep a record, as the
/// controller's access policy states it (`ACCESS_LOG_RETENTION.period`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "unit", content = "value")]
pub enum Retention {
    /// Records are kept forever (no period).
    #[default]
    Forever,
    /// Records older than this many days are reaped.
    Days(u32),
    /// Records older than the same calendar date this many years ago are
    /// reaped.
    Years(u32),
}

impl Retention {
    /// The period as ISO 8601 writes it, for messages.
    #[must_use]
    pub fn describe(self) -> String {
        match self {
            Retention::Forever => "no period (kept without end)".to_owned(),
            Retention::Days(days) => format!("P{days}D"),
            Retention::Years(years) => format!("P{years}Y"),
        }
    }
}

/// The `retry` table of a forwarding sink: how long the forwarder may wait
/// between two delivery attempts. A sink's forwarder retries until the record
/// is delivered, so the table has no attempt count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
pub struct SinkRetry {
    /// The longest wait between two delivery attempts after a failure.
    pub max_backoff: Duration,
}

impl Default for SinkRetry {
    fn default() -> Self {
        Self {
            max_backoff: Duration::from_mins(1),
        }
    }
}

/// The classic ATNA feed (`[audit.syslog]`): the DICOM PS3.15 §A.5 XML
/// record over syslog (IHE ITI TF-2 ITI-20; the RFC 5424 message over RFC 5425
/// TLS, sent through `ihe-atna`). Present, records are shipped.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct SyslogConfig {
    /// The Audit Record Repository, `tls://host:port`
    /// (`FERROEHR__AUDIT__SYSLOG__URL`): RFC 5425 TLS, on the §4.1 port 6514
    /// by default.
    pub url: SecretUrl,
    /// The TLS material of the connection to the ARR
    /// (`[audit.syslog.tls]`): the family's outbound TLS keys, the client
    /// identity for mutual TLS and the trust roots beside the platform's.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
    pub tls: TlsClientSection,
    /// `[audit.syslog.retry]`: the wait between two delivery attempts.
    pub retry: SinkRetry,
}

impl Default for SyslogConfig {
    fn default() -> Self {
        Self {
            url: SecretUrl::new(format!(
                "tls://localhost:{}",
                ihe_atna::atna::syslog::TLS_PORT
            )),
            tls: TlsClientSection::default(),
            retry: SinkRetry::default(),
        }
    }
}

impl SyslogConfig {
    /// The ARR address `url` names: a `tls://host:port` URL.
    ///
    /// # Errors
    /// A message naming `audit.syslog.url` when it is no `tls://` URL with a
    /// host and a port.
    pub fn address(&self) -> Result<url::Url, String> {
        let refused = || {
            format!(
                "audit.syslog.url ({}) must be a tls://host:port URL, such as tls://arr.example:6514 \
                 (RFC 5425 TLS)",
                self.url.redacted()
            )
        };
        let Ok(url) = url::Url::parse(self.url.expose().trim()) else {
            return Err(refused());
        };
        if url.scheme() != "tls" || url.host_str().is_none_or(str::is_empty) || url.port().is_none()
        {
            return Err(refused());
        }
        Ok(url)
    }
}

/// The RESTful-ATNA feed (`[audit.fhir_feed]`): ITI-20 **ATX: FHIR Feed**.
///
/// HTTP `POST {url}/AuditEvent` of the FHIR R4 `AuditEvent` (IHE BALP shape)
/// to an external Audit Record Repository. Present, records are shipped.
///
/// `ihe-atna`'s forwarder delivers it from the local store
/// (`audit.fhir_feed_outbox`), so a down ARR loses nothing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct FhirFeedConfig {
    /// `[audit.fhir_feed.endpoint]`, the family's outbound endpoint: the ARR's
    /// FHIR base URL (`url`; the `AuditEvent` endpoint is
    /// `{url}/AuditEvent`), the timeout of one `POST`, the `retry` of a
    /// delivery, the TLS and the credential, such as the OAuth 2.0 client
    /// credentials grant of the IHE IUA authorized client. Credentials in the
    /// URL are masked in every rendering.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
    pub endpoint: EndpointSection,
    /// How long the forwarder waits for a new record before it reads the
    /// store again (`FERROEHR__AUDIT__FHIR_FEED__POLL_INTERVAL`); at least
    /// 100 ms is waited.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub poll_interval: Duration,
}

impl Default for FhirFeedConfig {
    fn default() -> Self {
        Self {
            // NOTE: no specification governs this: our own design; a feed retries until the
            // record is delivered, so its rounds back off further than one call does.
            endpoint: EndpointSection {
                retry: ferrohealth_smart::config::endpoint::RetrySection {
                    max_backoff: Duration::from_mins(1),
                    ..ferrohealth_smart::config::endpoint::RetrySection::default()
                },
                ..EndpointSection::default()
            },
            poll_interval: Duration::from_secs(2),
        }
    }
}

/// ATNA audit configuration (`[audit]`). Every field has a default; the
/// all-defaults tree is **auditing on with only the local store active**.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
#[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
pub struct AuditConfig {
    /// Master switch (`FERROEHR__AUDIT__ENABLED`). **On by default** — every
    /// deployment gets a queryable audit trail with zero external
    /// dependencies (the sinks decide where records go).
    pub enabled: bool,
    /// Enterprise/site id → `AuditEnterpriseSiteID`
    /// (`FERROEHR__AUDIT__ENTERPRISE_SITE_ID`).
    pub enterprise_site_id: Option<String>,
    /// Audit source id → `AuditSourceID` and the destination participant
    /// (`FERROEHR__AUDIT__SOURCE_ID`). Unset, it is `[api] system_id`, which
    /// names this system and never the product (#6143).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// The `codeSystemName` of the deployment's own role vocabulary on a DICOM
    /// `RoleIDCode`: the RBAC roles a caller held, which no published code
    /// system names (`FERROEHR__AUDIT__ROLE_CODE_SYSTEM`). Unset, it is
    /// `[api] system_id`. No standard governs the name: our own design.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role_code_system: Option<String>,
    /// Fill value for empty mandatory fields
    /// (`FERROEHR__AUDIT__VALUE_IF_MISSING`).
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub value_if_missing: String,
    /// Skip successful-login records (`FERROEHR__AUDIT__SUPPRESS_LOGIN_EVENTS`).
    /// Rejected accesses (401/403) are always recorded.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub suppress_login_events: bool,
    /// Enrich the patient participant through an indexed lookup of
    /// `ehr.subject_id` (`FERROEHR__AUDIT__RESOLVE_SUBJECT`), memoized per
    /// EHR. On by default: the IHE BALP `Patient*` patterns and the
    /// patient-centric audit search need the subject.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub resolve_subject: bool,
    /// This node's advertised network address → the destination
    /// network-access-point (`FERROEHR__AUDIT__SERVER_HOST`); the
    /// `value_if_missing` fill when unset.
    pub server_host: Option<String>,
    /// The request header carrying the caller's declared purpose of use
    /// (`FERROEHR__AUDIT__PURPOSE_HEADER`), recorded on every access record.
    ///
    /// NEN 7513 asks on whose authority a record was accessed, and EHDS Art. 9
    /// asks why; neither is derivable from the request, so the caller declares
    /// it and the trail records what was declared. No openEHR spec governs
    /// this and IHE carries the equivalent in a SAML attribute rather than a
    /// header, so the header is our own design.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub purpose_header: String,
    /// The request header carrying the data permit the caller acts under
    /// (`FERROEHR__AUDIT__PERMIT_HEADER`), recorded on every access record.
    ///
    /// A secondary-use reader such as an ETL batch acts under a data permit a
    /// health data access body issued (`docs/law/eu/ehds/text.html` Art. 68),
    /// and the trail records which one beside the purpose. The value is the
    /// permit's identifier, 1 to 128 characters of letters, digits and
    /// `.` `_` `:` `/` `#` `-`; anything else is recorded as absent. No
    /// specification names a header for it: our own design.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub permit_header: String,
    /// The request header carrying the reason a caller states for an access
    /// that rests on a justification of the access policy rather than a care
    /// relationship (`FERROEHR__AUDIT__REASON_HEADER`), recorded with the
    /// access.
    ///
    /// FHIR R4 `AuditEvent.purposeOfEvent.text` carries the reason; no
    /// specification names a header for it, so the header, its encoding
    /// (percent-encoded UTF-8) and its bound of 1000 characters are our own
    /// design (#6587).
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub reason_header: String,
    /// The purpose codes this deployment accepts
    /// (`FERROEHR__AUDIT__PURPOSE_CODES`).
    ///
    /// Empty (the default) records whatever the caller declares. A non-empty
    /// list records a declared code only when it is on the list, so a
    /// deployment that has agreed a vocabulary does not accumulate a trail of
    /// free text that means nothing at review time.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub purpose_codes: Vec<String>,
    /// The code system `purpose_codes` belong to
    /// (`FERROEHR__AUDIT__PURPOSE_SYSTEM`), the canonical URL of a FHIR
    /// `CodeSystem`.
    ///
    /// The default is HL7's `ActReason` code system, which holds the
    /// `PurposeOfUse` codes and which a token's purposes are recorded under.
    /// The terminology server's `CodeSystem/$lookup` on this system gives each
    /// code the display text a client shows; no specification names the
    /// system of a purpose header, so the key is our own design.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "optional")))]
    pub purpose_system: String,
    /// `[audit.regulatory]`: the legal basis this deployment processes under
    /// and its controllers and processors, recorded on every access record.
    ///
    /// A deployment-level fact, not a per-request one: the controller
    /// establishes the GDPR Art. 6(1) point and the Art. 9(2) condition once
    /// (<https://eur-lex.europa.eu/eli/reg/2016/679/oj>), and Xt-EHR D5.2
    /// §7.2.7 asks the logging metadata to carry the legal basis and the
    /// controller and processor roles. Unset records none rather than a guess.
    #[cfg_attr(feature = "schema", schemars(extend("x-ferroehr-class" = "infrastructure")))]
    pub regulatory: ehds_logging::regulatory::Regulatory,
    /// `[audit.store]` — the local Audit Record Repository.
    pub store: StoreConfig,
    /// `[audit.syslog]` — the classic DICOM-over-syslog feed; absent, off.
    pub syslog: Option<SyslogConfig>,
    /// `[audit.fhir_feed]` — the RESTful-ATNA FHIR `AuditEvent` feed; absent,
    /// off.
    pub fhir_feed: Option<FhirFeedConfig>,
    /// `[audit.access_log]`: where the access log's checkpoints are published
    /// and the systems whose exported access logs are imported.
    pub access_log: crate::access_log::config::AccessLogConfig,
}

impl AuditConfig {
    /// The `AuditSourceID`: `[audit] source_id`, or the system identifier
    /// the assembled configuration fills it with; the service's default
    /// system identifier in a configuration built without one.
    #[must_use]
    pub fn source_id(&self) -> &str {
        self.source_id
            .as_deref()
            .unwrap_or(crate::service::DEFAULT_SYSTEM_ID)
    }

    /// The `codeSystemName` of the deployment's role vocabulary:
    /// `[audit] role_code_system`, or the system identifier as
    /// [`Self::source_id`] falls back.
    #[must_use]
    pub fn role_code_system(&self) -> &str {
        self.role_code_system
            .as_deref()
            .unwrap_or(crate::service::DEFAULT_SYSTEM_ID)
    }
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            enterprise_site_id: None,
            source_id: None,
            role_code_system: None,
            value_if_missing: "UNKNOWN".to_owned(),
            suppress_login_events: true,
            resolve_subject: true,
            server_host: None,
            purpose_header: "x-purpose-of-use".to_owned(),
            permit_header: "x-data-permit".to_owned(),
            reason_header: "x-access-reason".to_owned(),
            purpose_codes: Vec::new(),
            purpose_system: "http://terminology.hl7.org/CodeSystem/v3-ActReason".to_owned(),
            regulatory: ehds_logging::regulatory::Regulatory::default(),
            store: StoreConfig::default(),
            syslog: None,
            fhir_feed: None,
            access_log: crate::access_log::config::AccessLogConfig::default(),
        }
    }
}

/// The audit posture a deployment runs under, as boot, `/health/readiness` and
/// `/management/info` report it.
///
/// Auditing off is legitimate to run and wrong to run silently (#3238): it
/// leaves no access log and no EHDS logging component. It is stated once as
/// a [caution](Self::cautions), the same sentence on every surface, so a
/// collector can alert on it without parsing. With auditing on, every access
/// is refused that cannot be recorded, so no other posture needs a caution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AuditPosture {
    /// The `[audit] enabled` master switch.
    pub enabled: bool,
}

impl AuditPosture {
    /// The posture a configuration describes.
    #[must_use]
    pub fn of(config: &AuditConfig) -> Self {
        Self {
            enabled: config.enabled,
        }
    }

    /// The postures worth a warning, as the one sentence every surface shows;
    /// empty when auditing is on.
    #[must_use]
    pub fn cautions(self) -> Vec<&'static str> {
        if self.enabled {
            return Vec::new();
        }
        vec![
            "auditing is disabled: no access log is written and the EHDS logging \
             component is off (set [audit] enabled = true)",
        ]
    }

    /// The one-line summary the readiness indicator carries when the trail is on.
    #[must_use]
    pub fn summary(self) -> String {
        if self.enabled {
            "every access is recorded before it is reported".to_owned()
        } else {
            "auditing is disabled".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_on_with_store_only() {
        let c = AuditConfig::default();
        assert!(c.enabled, "auditing is on by default (owner posture)");
        assert!(c.syslog.is_none(), "forwarding is opt-in");
        assert!(c.fhir_feed.is_none(), "forwarding is opt-in");
        // RFC 5425 §4.1: syslog over TLS listens on 6514, the one transport
        // ITI TF-2 §3.20.4.1.2.1.1 recommends and `ihe-atna` sends.
        let syslog = SyslogConfig::default();
        assert_eq!(syslog.address().expect("the default").port(), Some(6514));
        assert_eq!(c.value_if_missing, "UNKNOWN");
        assert!(c.suppress_login_events);
        assert!(c.resolve_subject);
        assert_eq!(
            FhirFeedConfig::default().endpoint.retry.max_backoff,
            Duration::from_mins(1)
        );
    }

    #[test]
    fn the_syslog_address_is_a_tls_url_with_a_port() {
        let with = |url: &str| SyslogConfig {
            url: SecretUrl::new(url),
            ..SyslogConfig::default()
        };
        assert!(with("tls://arr.example:6514").address().is_ok());
        for bad in [
            "arr.example:6514",
            "tcp://arr.example:6514",
            "tls://arr.example",
            "",
        ] {
            let err = with(bad).address().expect_err(bad);
            assert!(err.contains("audit.syslog.url"), "{err}");
        }
    }
}

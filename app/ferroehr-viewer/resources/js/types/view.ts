// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** How a read of the CDR failed (`cdr::Failure`): a kind and the status, never a body. */
export type Failure = {
    kind: 'forbidden' | 'refused' | 'unreachable' | 'unreadable';
    status: number | null;
};

/** One part of a page, read on its own (`views::part::Part`). */
export type Part<T> = { state: 'read'; value: T } | { state: 'failed'; failure: Failure };

/** Whether the CDR answers its status document (`CdrState`). */
export type CdrState = { state: 'up'; version: string; sandbox: Sandbox | null } | { state: 'down' };

/** The band a `sandbox` CDR raises: the count of open production safeguards, `null` when the user may not read it (`Sandbox`). */
export type Sandbox = { open: number | null };

/** One EHR of the patient list, which is also a record's header (`views::patients::Row`). */
export type PatientRow = {
    ehrId: string;
    name: string | null;
    birthDate: string | null;
    sex: string | null;
    /** The last characters of the subject id; the server sends nothing more. */
    subjectLast: string | null;
    namespace: string | null;
    compositions: number;
    lastCommitted: string | null;
    queryable: boolean;
    modifiable: boolean;
};

/** One composition of a record's list (`views::compositions::Row`). */
export type CompositionRow = {
    uid: string | null;
    name: string | null;
    template: string | null;
    composer: string | null;
    start: string | null;
    version: number | null;
};

/** How a version was committed (`views::composition::Commit`). */
export type Commit = { committed: string; committer: string | null; change: string; description: string | null };

/** One version of a composition (`views::composition::Shown`). */
export type ShownVersion = {
    uid: string;
    number: number | null;
    name: string | null;
    /** The composition as canonical JSON, none for a deleted version. */
    document: string | null;
    commit: Commit;
    lifecycle: string;
    signed: boolean;
    attestations: number;
};

/** One version of a revision history (`views::composition::Revision`). */
export type Revision = { uid: string; number: number | null; commit: Commit | null; later: number };

/** A problem or diagnosis of a record (`views::record::Problem`). */
export type Problem = {
    composition: string | null;
    name: string | null;
    terminology: string | null;
    code: string | null;
    onset: string | null;
    severity: string | null;
    recorder: string | null;
    resolved: string | null;
};

/** A medication order of a record (`views::record::Order`). */
export type Order = {
    composition: string | null;
    medication: string | null;
    directions: string | null;
    route: string | null;
    start: string | null;
    stop: string | null;
    prescriber: string | null;
};

/** A vital sign of the summary's strip (`cdr::record::Vital`). */
export type Vital = 'bloodPressure' | 'pulse' | 'temperature' | 'respiration' | 'spo2' | 'consciousness' | 'news2';

/** The latest reading of a vital sign (`views::record::Reading`). */
export type Reading = {
    vital: Vital;
    composition: string | null;
    time: string | null;
    value: string | null;
    status: string | null;
    units: string | null;
    second: string | null;
};

/** A laboratory result for one analyte (`views::record::Analyte`). */
export type Analyte = {
    composition: string | null;
    test: string | null;
    name: string | null;
    value: string | null;
    units: string | null;
    status: string | null;
    low: string | null;
    high: string | null;
    guidance: string | null;
    time: string | null;
    laboratory: string | null;
};

/** A record's current `EHR_STATUS` (`views::status::Status`); the subject id itself never arrives. */
export type EhrStatusView = {
    version: string | null;
    number: number | null;
    queryable: boolean;
    modifiable: boolean;
    hasSubject: boolean;
    namespace: string | null;
    otherDetails: string | null;
};

/** The facts of a record's `EHR` (`views::status::EhrFacts`). */
export type EhrFacts = { created: string; system: string };

/** What one committed version is (`views::contributions::Committing`). */
export type Committing =
    | { kind: 'composition'; name: string | null }
    | { kind: 'ehrStatus' | 'ehrAccess' | 'directory' }
    | { kind: 'other'; name: string };

/** One contribution of a record (`views::contributions::Row`). */
export type ContributionRow = {
    uid: string;
    committed: string;
    committer: string | null;
    byPerson: boolean;
    change: string;
    versions: Part<Committing[]>;
};

/** The contributions of a window of days (`views::contributions::Window`). */
export type ContributionWindow = {
    days: number;
    from: string;
    rows: ContributionRow[];
    capped: boolean;
    total: number;
};

/** One production safeguard (`views::server::Safeguard`). */
export type Safeguard = { token: string; standing: 'open' | 'accepted' | 'closed' };

/** The CDR's full status with its safeguards (`views::server::Standings`). */
export type ServerStatus = {
    serverVersion: string;
    restApiVersion: string;
    timestamp: string;
    licence: { state: string; permittedUse: string | null; licensee: string | null; notAfter: string | null };
    deployment: { profile: string; gaps: string[]; accepted: string[] };
    support: { releaseDate: string | null; ends: string | null; status: string };
    safeguards: Safeguard[];
};

/** The CDR's readiness with each indicator (`ferrohealth_health::document::Readiness`). */
export type Readiness = {
    state: 'up' | 'degraded' | 'down';
    phase: 'booting' | 'serving' | 'draining';
    indicators: { name: string; state: 'up' | 'degraded' | 'down'; detail?: string | null }[];
};

/** The CDR's build (`cdr::server::Build`). */
export type ServerBuild = {
    version: string;
    commit: string;
    built: string;
    rustc: string;
    specProfile: string;
    spec: { itsRest: string; aql: string; rm: string };
};

/** One stored query of the list, by its latest version (`views::stored::Listed`). */
export type StoredListed = {
    qualified: string;
    namespace: string | null;
    name: string;
    version: string;
    versions: number;
    parameters: string[];
    saved: string;
};

/** One version of a stored query (`views::stored::Revision`). */
export type StoredRevision = { version: string; saved: string; aql: string; parameters: string[] };

/** One stored query with its versions, highest first (`views::stored::Detail`). */
export type StoredDetail = { qualified: string; name: string; kind: string; versions: StoredRevision[] };

/** One page of the rows a run answered (`views::stored::Ran`). */
export type StoredRan = {
    columns: string[];
    rows: unknown[][];
    page: number;
    size: number;
    more: boolean;
    request: string;
};

/** The repository's identity (`cdr::server::Identity`). */
export type RepositoryIdentity = { systemId: string | null; profile: string | null };

/** One identity message the CDR refused (`cdr::identity::Refused`). */
export type RefusedMessage = {
    messageId: string;
    reason: string;
    receivedAt: string;
    at: string;
    attempts: number;
    identities: number;
    splits: { identifiers: number; subjects: number }[];
};

/** The CDR's integrity sweep report (`cdr::integrity::Report`). */
export type IntegrityReport = {
    checked: number;
    withBody: number;
    mismatchCount: number;
    mismatches: { object: string; version: number; kind: string; defect: string }[];
    truncated: boolean;
    elapsedMs: number;
};

/** The base paths of the CDR's interfaces (`cdr::server::Bases`). */
export type ServerBases = {
    openehr: string;
    extensions: string;
    management: string;
    openapi: string | null;
    prometheus: string | null;
};

/** The SMART discovery document's shown parts (`cdr::server::Discovery`). */
export type SmartDiscovery = {
    issuer: string;
    grantTypes: string[];
    challengeMethods: string[];
    scopes: string[];
    capabilities: string[];
};

/** What the Metrics page shows (`views::metrics::Metrics`). */
export type ServerMetrics = {
    traffic: {
        requests: number;
        errors: number;
        routes: { method: string; template: string; calls: number; p50: number | null; p95: number | null }[];
    } | null;
    gauges: { name: string; help: string | null; labels: string; value: number }[];
};

/** The CDR's log filter (`cdr::server::Loggers`). */
export type Loggers = { filter: string; boot: string };

/** One database pool's connections (`views::activity::Pool`). */
export type DatabasePool = { name: string; inUse: number; idle: number };

/** One section of the CDR's configuration (`views::settings::Section`). */
export type SettingsSection = { name: string; entries: { key: string; value: string | null }[] };

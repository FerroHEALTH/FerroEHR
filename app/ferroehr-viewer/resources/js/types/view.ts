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
export type Commit = {
    committed: string;
    committer: string | null;
    change: string;
    description: string | null;
};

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
export type Revision = {
    uid: string;
    number: number | null;
    commit: Commit | null;
    later: number;
};

/** One reference of a folder (`views::directory::Reference`). */
export type FolderReference = {
    object: string | null;
    /** The latest version of the composition, null for anything the record's compositions do not hold. */
    version: string | null;
    name: string | null;
    template: string | null;
    committed: string | null;
};

/** One folder of a directory, in document order (`views::directory::FolderRow`). */
export type FolderRow = {
    /** Its position in the tree (`0.1`), empty for the root. */
    key: string;
    name: string;
    depth: number;
    references: FolderReference[];
};

/** A version of a record's directory (`views::directory::Directory`). */
export type DirectoryView = { version: string | null; number: number | null; folders: FolderRow[] };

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

/** One care relationship of a record (`views::care::Row`). */
export type CareRow = {
    uid: string | null;
    carer: Part<string>;
    kind: string;
    role: { text: string; code: string | null } | null;
    from: string | null;
    until: string | null;
    path: 'direct' | 'team';
    state: 'live' | 'planned' | 'ended';
};

/** One party of the party list (`views::parties::Row`). */
export type PartyRow = {
    uid: string;
    name: string | null;
    kind: 'PERSON' | 'ORGANISATION' | 'GROUP' | 'AGENT' | 'ROLE' | null;
    issuer: string | null;
    /** The whole identifier of a party that is no person. */
    identifier: string | null;
    /** The last characters of a person's identifier; the server sends nothing more. */
    identifierLast: string | null;
    roles: string[];
    relationships: number;
};

/** A care role: its text, its code and the code's terminology (`cdr::care_write::CareRole`). */
export type CareRole = { text: string; code: string; terminology: string };

/** What an item tag is on (`views::tags::Kind`). */
export type TagKind = 'composition' | 'ehrStatus' | 'directory' | 'unknown';

/** One item tag of a record (`views::tags::Row`). */
export type TagRow = {
    key: string;
    value: string | null;
    path: string | null;
    on: TagKind;
    name: string | null;
    number: number | null;
    target: string;
};

/** An object a new tag may be set on (`views::tags::Choice`). */
export type TagChoice = {
    on: 'composition' | 'ehrStatus';
    uid: string;
    name: string | null;
    start: string | null;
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
export type StoredRevision = {
    version: string;
    saved: string;
    aql: string;
    parameters: string[];
};

/** One stored query with its versions, highest first (`views::stored::Detail`). */
export type StoredDetail = {
    qualified: string;
    name: string;
    kind: string;
    versions: StoredRevision[];
};

/** One page of the rows a run answered (`views::stored::Ran`). */
export type StoredRan = {
    columns: string[];
    rows: unknown[][];
    page: number;
    size: number;
    more: boolean;
    request: string;
};

/** One attribute of a scope with its values (`views::access::Facet`). */
export type ScopeFacet = { kind: string; values: string[] };

/** One directive of a record's access settings (`views::access::Directive`). */
export type AccessDirective = {
    name: string;
    kind: string;
    effect: string;
    covers: ScopeFacet[][];
    names: ScopeFacet[][];
    purposes: string[];
    from: string | null;
    until: string | null;
    emergency: boolean;
};

/** A record's access settings (`views::access::Settings`). */
export type AccessSettings =
    | {
          kind: 'directives';
          version: string | null;
          number: number | null;
          defaultAccess: string;
          directives: AccessDirective[];
      }
    | { kind: 'other'; scheme: string | null };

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

/** A coded value of the access log, its code and its rubric (`views::access_log::Coded`). */
export type LogCoded = { code: string; rubric: string };

/** Who accessed a record (`views::access_log::Who`). */
export type LogAccessor = {
    kind: LogCoded;
    name: string | null;
    login: string | null;
    isSubject: boolean;
    roles: string[];
    provider: string | null;
};

/** One item an access reached (`views::access_log::Reached`). */
export type LogReached = {
    rmType: string | null;
    template: string | null;
    version: string | null;
    delivered: boolean;
};

/** One entry of a record's access log (`views::access_log::Row`). */
export type LogRow = {
    uid: string;
    recorded: string;
    accessor: LogAccessor;
    action: LogCoded;
    reached: LogReached[];
    outcome: LogCoded;
    ground: 'justification' | 'emergency' | null;
    ownLogRead: boolean;
};

/** One record of the access log list (`views::access_log::Listed`). */
export type LogListed =
    | ({ kind: 'entry' } & LogRow)
    | { kind: 'tombstone'; uid: string; recorded: string; removed: string };

/** The access log records of a window of days (`views::access_log::Window`). */
export type LogWindow = { days: number; rows: LogListed[]; capped: boolean };

/** One record of the access log, as its page draws it (`views::access_log::Record`). */
export type LogRecord =
    | ({
          kind: 'entry';
          operation: string | null;
          refusal: LogCoded | null;
          purposes: string[];
          authorisations: LogCoded[];
          careRole: LogCoded | null;
          client: string | null;
          requestId: string | null;
      } & LogRow)
    | { kind: 'tombstone'; uid: string; recorded: string; removed: string; grounds: string[] };

/** The numeric bounds a value keeps to, either end open (`views::form::Bounds`). */
export type Bounds = { min: number | null; max: number | null };

/** The kind of an input's value (Simplified Formats `master04`, "Web Template Metadata"). */
export type InputKind =
    | 'TEXT'
    | 'CODED_TEXT'
    | 'DATE'
    | 'TIME'
    | 'DATETIME'
    | 'BOOLEAN'
    | 'INTEGER'
    | 'DECIMAL'
    | 'DURATION'
    | 'QUANTITY'
    | 'COUNT'
    | 'PROPORTION';

/** One input of a form's field, by the FLAT key it writes (`views::form::Input`). */
export type FormInput = {
    key: string;
    suffix: string | null;
    kind: InputKind;
    choices: { value: string; label: string; bounds?: Bounds }[];
    bounds?: Bounds;
};

/** One field of a form (`views::form::Field`). */
export type FormField = { key: string; label: string; required: boolean; rmType: string; inputs: FormInput[] };

/** The fields under one item of the composition (`views::form::Group`). */
export type FormGroup = { name: string; archetype: string | null; fields: FormField[] };

/** The form a template builds (`views::form::Form`). */
export type TemplateForm = { template: string; language: string; groups: FormGroup[] };
/** A patient a result names by EHR id (`views::aql::Named`). */
export type NamedPatient = { ehrId: string; name: string | null; birthDate: string | null; sex: string | null };

/** Where an AQL text leaves its grammar (`views::aql::Diagnostic`). */
export type AqlDiagnostic = {
    fault: 'token' | 'unexpected' | 'ended' | 'tooDeep';
    line: number;
    column: number;
    found: string | null;
};

/** The check of an AQL text with the CDR's own parser (`views::aql::Checked`). */
export type AqlChecked = { diagnostics: AqlDiagnostic[]; parameters: string[]; windowed: boolean };

/** A template the builder can start from (`views::build::Template`). */
export type BuildTemplate = { id: string; concept: string };

/** The archetype root a data point lies under (`views::build::Root`). */
export type BuildRoot = { rmType: string; archetypeId: string; label: string };

/** A data point of a template (`views::build::Point`). */
export type BuildPoint = {
    key: string;
    id: string;
    label: string;
    rmType: string;
    root: BuildRoot;
    path: string;
    compared: string;
    units: string[];
};

/** The template a query is built from (`views::build::Built`). */
export type Built = { id: string; composition: string; points: BuildPoint[] };

/** One criterion of a cohort (`views::cohort::Criterion`). */
export type CohortCriterion =
    | { kind: 'problem'; code: string; subtypes: boolean }
    | { kind: 'result'; analyte: string; above: string; unit: string; days: number }
    | { kind: 'age'; years: number };

/** What one step of a cohort counted (`views::cohort::Counted`). */
export type CohortCounted = { kind: 'exactly'; n: number } | { kind: 'fewerThan'; n: number };

/** A register of the access policy (`cdr::registers::Register`). */
export type RegisterKey = 'professionals' | 'careUnits' | 'agents';

/** One register with what it holds (`views::access::RegisterRow`). */
export type RegisterRow = { register: RegisterKey; held: Part<{ entries: number; changed: string | null }> };

/** A `DV_INTERVAL<DV_DATE>` by its bounds, either open (`cdr::grants::Validity`). */
export type Validity = { lower: string | null; upper: string | null };

/** An element that qualifies a grant (`cdr::grants::Qualifier`). */
export type Qualifier = { code: string; text: string };

/** The party a role is performed by (`views::access::PerformerView`). */
export type Performer = {
    id: string;
    kind: 'PERSON' | 'ORGANISATION' | 'GROUP' | 'AGENT' | 'ROLE' | null;
    name: string | null;
};

/** One role that holds a grant (`views::access::RoleRow`). */
export type GrantRoleRow = {
    id: string;
    name: string;
    performer: Performer;
    operations: string[];
    qualifiers: Qualifier[];
    validity: Validity;
    inForce: boolean;
};

/** One system agent (`views::access::AgentRow`). */
export type AgentRow = { id: string; name: string; clientId: string; issuer: string; actsFor: string[] };

/** A list and whether the CDR held more than it read (`views::access::Listing`). */
export type Listing<T> = { rows: T[]; capped: boolean };

/** One grant of a role (`views::access::GrantView`). */
export type GrantView = {
    operation: string;
    rubric: string;
    qualifiers: Qualifier[];
    validity: Validity;
    inForce: boolean;
};

/** One role with its grants, its performer and its versions (`views::access::RoleDetail`). */
export type RoleDetail = {
    id: string;
    name: string;
    grants: GrantView[];
    performer: Performer;
    validity: Validity;
    inForce: boolean;
    history: Part<{ versions: number; created: Commit; changed: Commit }>;
};

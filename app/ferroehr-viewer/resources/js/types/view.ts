// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** How a read of the CDR failed (`cdr::Failure`): a kind and the status, never a body. */
export type Failure = {
    /** `off` is a management endpoint the CDR has switched off, which `ManagementOff` explains once per page. */
    kind: 'forbidden' | 'refused' | 'unreachable' | 'unreadable' | 'off';
    status: number | null;
};

/** One part of a page, read on its own (`views::part::Part`). */
export type Part<T> = { state: 'read'; value: T } | { state: 'failed'; failure: Failure };

/** Whether the CDR answers its status document (`CdrState`). */
export type CdrState = { state: 'up'; version: string; sandbox: Sandbox | null } | { state: 'down' };

/** The band a `sandbox` CDR raises: the count of open production safeguards, `null` when the user may not read it (`Sandbox`). */
export type Sandbox = { open: number | null };

/** Why the CDR names nobody for a person who holds a name (`cdr::patients::NameUnknown`). */
export type NameUnknown = 'several' | 'parts';

/** Whom a record is about, the head of its pages (`views::patients::Head`). */
export type PatientRow = {
    ehrId: string;
    name: string | null;
    nameUnknown: NameUnknown | null;
    birthDate: string | null;
    sex: string | null;
    /** The last characters of the subject id; the server sends nothing more. */
    subjectLast: string | null;
    namespace: string | null;
    queryable: boolean;
    modifiable: boolean;
    /** Since when the record is archived, whole or in part; its lists leave its archived content out. */
    archivedAt: string | null;
    /** Since when a merge with another patient is undone while nobody has decided whose its documents are. */
    undoneMergeSince: string | null;
    /** The day since when nobody knows whether another record is the patient's too. */
    inDoubtSince: string | null;
    /** The other records of the same patient the user may read, newest first. */
    others: OtherRecord[];
    /** Whether one that is archived or not queryable is not among them. */
    othersUntold: boolean;
};

/** Another record of the same patient (`cdr::record_subject::OtherRecord`). */
export type OtherRecord = { ehrId: string; created: string };

/** The last version of a branch (`views::composition::Branch`). */
export type Branch = { uid: string; tree: string };

/** The compositions whose newest version lacks a change made here (`views::composition::Lacking`). */
export type Lacking = { rows: { name: string | null; branches: Branch[] }[]; more: boolean };

/** One EHR of the patient list (`views::patients::Row`). */
export type ListedPatient = PatientRow & {
    /** When the EHR was created, `null` for a record read by itself. */
    created: string | null;
};

/** How far a version that is no finished one is: being written, or given up (`cdr::lifecycle::Draft`). */
export type Draft = 'incomplete' | 'abandoned';

/** Who composed a document (`views::record::writer::Writer`). */
export type Writer = {
    patient: boolean;
    relationship: string | null;
    name: string | null;
    /** The class of the party the document refers to without a name. */
    reference: string | null;
};

/** One composition of a record's list (`views::compositions::Row`). */
export type CompositionRow = {
    uid: string | null;
    draft: Draft | null;
    name: string | null;
    template: string | null;
    composer: Writer;
    start: string | null;
    committed: string | null;
    version: number | null;
};

/** Who a committer is to the record (`views::composition::CommittedBy`). */
export type CommittedBy = 'person' | 'representative' | 'other';

/** How a version was committed (`views::composition::Commit`). */
export type Commit = {
    committed: string;
    committer: string | null;
    /** Who the committer is to the record. */
    by: CommittedBy;
    change: string;
    description: string | null;
};

/** One version of a composition (`views::composition::Shown`). */
export type ShownVersion = {
    uid: string;
    number: number | null;
    /** Its place in the tree, such as `2`, or `1.1.2` on a branch. */
    tree: string | null;
    name: string | null;
    /** The composition as canonical JSON, none for a deleted version. */
    document: string | null;
    commit: Commit;
    /** Where it was committed first, null for a version written here. */
    original: { commit: Commit; system: string } | null;
    lifecycle: string;
    signed: boolean;
    attestations: number;
};

/** One version of a revision history (`views::composition::Revision`). */
export type Revision = {
    uid: string;
    number: number | null;
    /** Its place in the tree, such as `2`, or `1.1.2` on a branch. */
    tree: string | null;
    /** The place of the version it follows, when the history holds it. */
    before: string | null;
    commit: Commit | null;
    later: number;
};

/** One reference of a folder (`views::directory::Reference`). */
export type FolderReference = {
    object: string | null;
    /** The latest version of the composition, null for anything the record's compositions do not hold. */
    version: string | null;
    draft: Draft | null;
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

/** Whom an entry is about when that is not the patient (`views::record::About`). */
export type About = { relationship: string | null; name: string | null };

/** What an interval event says of its values (`views::record::Summarised`). */
export type Summarised = { code: string; text: string | null; width: string | null };

/** The state a step left an order in, its code null when the record leaves it open (`views::record::State`). */
export type OrderState = { code: string | null; step: string | null; at: string | null; draft: Draft | null };

/** A problem or diagnosis of a record (`views::record::Problem`). */
export type Problem = {
    about: About | null;
    composition: string | null;
    draft: Draft | null;
    name: string | null;
    terminology: string | null;
    code: string | null;
    onset: string | null;
    severity: string | null;
    recorder: Writer | null;
    resolved: string | null;
    /** Where the record says it stands; `open` when no end is recorded and nothing says more. */
    standing: ProblemStanding;
    sections: Sections;
};

/** Where a problem stands (`views::record::problem::Standing`). */
export type ProblemStanding =
    | 'active'
    | 'relapsed'
    | 'remission'
    | 'open'
    | 'past'
    | 'inactive'
    | 'resolved'
    | 'refuted';

/** The names of the sections around an entry, or `null` when they are not known. */
export type Sections = string[] | null;

/** What a record states is not there or not known (`views::record::stated::Statement`). */
export type Statement = {
    about: About | null;
    composition: string | null;
    draft: Draft | null;
    words: string | null;
    details: string[];
    start: string | null;
    committed: string | null;
    sections: Sections;
};

/** A medication order of a record (`views::record::Order`). */
export type Order = {
    about: About | null;
    composition: string | null;
    draft: Draft | null;
    medication: string | null;
    directions: string | null;
    route: string | null;
    start: string | null;
    stop: string | null;
    prescriber: Writer | null;
    expiry: string | null;
    narrative: string | null;
    state: OrderState | null;
    sections: Sections;
};

/** A vital sign of the summary's strip (`cdr::record::Vital`). */
export type Vital = 'bloodPressure' | 'pulse' | 'temperature' | 'respiration' | 'spo2' | 'consciousness' | 'news2';

/** The latest reading of a vital sign (`views::record::Reading`). */
export type Reading = {
    vital: Vital;
    composition: string | null;
    draft: Draft | null;
    time: string | null;
    value: string | null;
    status: string | null;
    units: string | null;
    second: string | null;
    /** How the value lies to its magnitude, `<` for below it; null is the point. */
    bound: string | null;
    secondBound: string | null;
    /** The decimals the value was stated with, null when the record does not say. */
    precision: number | null;
    secondPrecision: number | null;
    summarised: Summarised | null;
};

/** A composition a legal mark's dialog offers (`views::marks::Choice`). */
export type MarkChoice = { voId: string; name: string; start: string | null };

/** The identifier a party is shown by: whole in `id`, or the last characters of a masked one in `last` (`views::party_list::Shown`). */
export type ShownIdentifier = {
    issuer: string | null;
    id: string | null;
    last: string | null;
};

/** One party as the party list names it (`views::party_list::Named`). */
export type NamedParty = {
    uid: string;
    kind: 'PERSON' | 'ORGANISATION' | 'GROUP' | 'AGENT' | 'ROLE';
    /** The type of party, null when its name or its kind says the same. */
    type: string | null;
    name: string | null;
    identifier: ShownIdentifier | null;
    /** The codes of the operations a role grants. */
    grants: string[];
};

/** One row of the party list (`views::party_list::Row`). */
export type ListedParty = NamedParty & {
    /** Who performs a role; null when the user may not read that party. */
    performer: NamedParty | null;
    roles: NamedParty[];
    relationships: number;
};

/** One party a form offers (`views::parties::Row`). */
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

/** An ADL release (`views::templates::Adl`). */
export type Adl = '1.4' | '2';

/** One template of the list, which is also a template's header (`views::templates::Row`). */
export type TemplateRow = {
    id: string;
    concept: string;
    adl: Adl;
    archetypes: number | null;
    compositions: number | null;
    uploaded: string;
};

/** A care role: its text, its code and the code's terminology (`cdr::care_write::CareRole`). */
export type CareRole = { text: string; code: string; terminology: string };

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
    /** Whether the query carries its own `LIMIT` or `TOP`. */
    windowed: boolean;
    /** Whether it has no `ORDER BY`, so that its pages can repeat or miss a row. */
    unordered: boolean;
};

/** One attribute of a scope with its values (`views::access::Facet`). */
export type ScopeFacet = { kind: string; values: string[] };

/** An access directive (`views::access_rules::Directive`): of a record's settings or of the policy. */
export type AccessDirective = {
    name: string;
    kind: string;
    effect: string;
    covers: ScopeFacet[][];
    names: ScopeFacet[][];
    operations: string[];
    purposes: string[];
    from: string | null;
    until: string | null;
    emergency: boolean;
    exceptions: AccessDirective[];
    undrawn: string[];
};

/** The controller's marking of a record (`views::access_settings::Marking`). */
export type Marking = { level: string; at: string; by: string | null; reason: string | null };

/** A record's access settings (`views::access::Settings`). */
export type AccessSettings =
    | {
          kind: 'directives';
          version: string | null;
          number: number | null;
          defaultAccess: string;
          directives: AccessDirective[];
          marking: Marking | null;
          exclusions: AccessDirective[];
          undrawn: string[];
      }
    | { kind: 'other'; scheme: string | null };

/** A coded value of the access log, its code and its rubric (`views::access_log::Coded`). */
export type LogCoded = { code: string; rubric: string };

/** Who accessed a record (`views::access_log::Who`). */
export type LogAccessor = {
    kind: LogCoded;
    name: string | null;
    /** Why an accessor the log holds by reference has no name here. */
    unnamed: 'hidden' | 'failed' | null;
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

/** One record of an access log list (`views::access_log::Listed`). */
export type LogListed =
    | ({ kind: 'entry' } & LogRow)
    | { kind: 'tombstone'; uid: string; recorded: string; removed: string };

/** A record's current `EHR_STATUS` (`views::status::Status`); the subject id itself never arrives. */
export type EhrStatusView = {
    version: string | null;
    number: number | null;
    queryable: boolean;
    modifiable: boolean;
    hasSubject: boolean;
    namespace: string | null;
    /** `other_details` as canonical JSON. */
    otherDetails: string | null;
};

/** The lifecycle state of a version a form edits and those the next may have, by code (`views::lifecycle::States`). */
export type LifecycleStates = { lifecycle: string | null; nextStates: string[] };

/** A version of a composition a form edits (`handlers::compose::Edited`). */
export type EditedVersion = LifecycleStates & {
    uid: string;
    number: number | null;
    name: string | null;
    template: string | null;
};

/** The numeric bounds a value keeps to, either end open (`views::form::Bounds`). */
export type Bounds = { min: number | null; max: number | null };

/** The decimals a template takes of a number, either end open (`views::form::precision::Precision`). */
export type Precision = { min: number | null; max: number | null };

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
    choices: { value: string; label: string; bounds?: Bounds; precision?: Precision }[];
    bounds?: Bounds;
    precision?: Precision;
};

/** One field of a form (`views::form::Field`). */
export type FormField = {
    key: string;
    label: string;
    required: boolean;
    rmType: string;
    inputs: FormInput[];
    /** The input of the `magnitude_status` a stored value has. */
    status?: FormInput;
    /** The RM attributes of the stored value that go when it changes. */
    goes?: string[];
    /** The stored value and why the form does not write the field. */
    locked?: { reason: 'kind' | 'otherKind' | 'unlisted' | 'part' | 'place' | 'twin'; texts: string[] };
    /** The stored value the template does not allow, by the input that holds it: the field stays open. */
    unlisted?: { key: string; value: string; label: string };
    /** The keys of the fields for the other kinds of value its element may hold. */
    otherKinds?: string[];
    /** Whether the stored value cannot be cleared. */
    mandatory?: boolean;
    /** What clearing the stored value takes out, and the entry that stays. */
    clearing?: { parts: string[]; clusters: string[]; stays: string };
};

/** A section around an entry (`views::form::cards::Section`). */
export type FormSection = {
    key: string;
    name: string;
    /** Whether the template asks for it. */
    required: boolean;
};

/** The fields of one entry, or of another item that is no section (`views::form::cards::Group`). */
export type FormGroup = {
    key: string;
    /** The sections around it, the outermost first. */
    sections: FormSection[];
    name: string;
    archetype: string | null;
    /** Whether the template asks for it in the sections around it. */
    required: boolean;
    fields: FormField[];
    /** How many stored values of the item the form does not show. */
    more?: number;
};

/** The form a template builds (`views::form::Form`). */
export type TemplateForm = {
    template: string;
    language: string;
    /** The codes of the care settings a composition of the template may name. */
    settings: string[];
    groups: FormGroup[];
};

/** The form of a version and the text each of its inputs holds (`handlers::compose::OpenedForm`). */
export type OpenedForm = { form: TemplateForm; filled: Record<string, string> };

/** A patient a result names by EHR id (`views::aql::Named`). */
export type NamedPatient = {
    ehrId: string;
    name: string | null;
    nameUnknown: NameUnknown | null;
    birthDate: string | null;
    sex: string | null;
};

/** Where an AQL text leaves its grammar (`views::aql::Diagnostic`). */
export type AqlDiagnostic = {
    fault: 'token' | 'unexpected' | 'ended' | 'tooDeep';
    line: number;
    column: number;
    found: string | null;
};

/** The check of an AQL text with the CDR's own parser (`views::aql::Checked`). */
export type AqlChecked = {
    diagnostics: AqlDiagnostic[];
    parameters: string[];
    windowed: boolean;
    topped: boolean;
    ordered: boolean;
};

/** The entry a data point is read from, or the composition by an empty key (`views::build::Root`). */
export type BuildRoot = { key: string; rmType: string; predicate: string; within: string[]; path: string };

/** A data point of a template (`views::build::Point`). */
export type BuildPoint = {
    key: string;
    id: string;
    label: string;
    place: string;
    rmType: string;
    root: BuildRoot;
    path: string;
    event: string | null;
    compared: string;
    units: string[];
    /** The codes a coded text takes, when the template lists them all. */
    choices: { code: string; label: string }[];
};

/** The template a query is built from (`views::build::Built`). */
export type Built = {
    id: string;
    composition: string;
    points: BuildPoint[];
    /** How many data points of each type the builder does not offer. */
    leftOut: Partial<Record<string, number>>;
};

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

/** A list and whether the CDR held more than it read (`views::access::Listing`). */
export type Listing<T> = { rows: T[]; capped: boolean };

/** Whether a grant or a role holds now, or when it does (`cdr::grants::Standing`). */
export type Standing = 'inForce' | 'planned' | 'ended' | 'never';

/** One grant of a role (`views::access::GrantView`). */
export type GrantView = {
    operation: string;
    rubric: string;
    qualifiers: Qualifier[];
    validity: Validity;
    standing: Standing;
};

/** A purpose of use the CDR accepts (`cdr::purpose::Code`). */
export type Purpose = { code: string; display: string | null };

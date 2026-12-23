// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The FerroEHR CDR the screens read, on loopback in CI only: it answers each read the viewer makes
// with the invented fixture under `tests/fixtures/cdr/`, the same documents the Rust suite reads
// as the `openehr-its` types, so every answer is one the CDR could give. The count of each day's
// commits is made up from the day, so the chart has a shape. No specification governs the stub
// itself: our own test design.

import { readFileSync } from 'node:fs';
import { createServer, type IncomingMessage } from 'node:http';

/** Where the CDR listens; the viewer's `[cdr]` names the same root. */
const BASE = 'http://127.0.0.1:18080';

/** The product root every path is under. */
const ROOT = '/ferroehr/rest/';

const fixtures = new URL('../fixtures/cdr/', import.meta.url);

/** The fixture each read is answered with, by method and path below the root. */
const answers = new Map<string, string>([
    ['GET status', 'status.json'],
    ['GET openehr/v1/definition/template/adl1.4', 'templates-adl1.4.json'],
    ['GET openehr/v1/definition/template/adl2', 'templates-adl2.json'],
    ['GET openehr/v1/definition/query', 'stored-queries.json'],
    ['GET extensions/v1/access/purposes', 'access-purposes.json'],
    ['GET extensions/v1/admin/retention/policy', 'retention-policy.json'],
    ['GET extensions/v1/admin/retention/due', 'retention-due.json'],
    [
        'GET extensions/v1/terminology/HL7_ParticipationType/value_set/http:%2F%2Fterminology.hl7.org%2FValueSet%2Fv3-ParticipationType',
        'care-roles.json',
    ],
]);

/** The fixture each write is answered with, `201`, by method and path below the root. */
const created = new Map<string, string>([
    ['POST openehr/v1/ehr', 'ehr-created.json'],
    ['POST extensions/v1/message/import', 'extract-imported.json'],
    ['POST extensions/v1/care_relationship', 'care-relationships.json'],
]);

/** The vital sign each archetype of the summary's strip holds, by the fixture it names. */
const VITALS: [string, string][] = [
    ['OBSERVATION.blood_pressure.v2', 'blood-pressure'],
    ['OBSERVATION.pulse.v2', 'pulse'],
    ['OBSERVATION.body_temperature.v2', 'temperature'],
    ['OBSERVATION.respiration.v2', 'respiration'],
    ['OBSERVATION.pulse_oximetry.v1', 'spo2'],
    ['OBSERVATION.acvpu.v1', 'consciousness'],
    ['OBSERVATION.news2.v1', 'news2'],
];

/** A stored query's versions, below the root (ITS-REST 1.1.0 Definition API). */
const STORED_QUERY = /^openehr\/v1\/definition\/query\/(.+)$/;

/** A run of a stored query, below the root (ITS-REST 1.1.0 Query API); `aql` is the ad hoc run. */
const STORED_RUN = /^openehr\/v1\/query\/(?!aql$)[^/]+(\/[^/]+)?$/;

/** The deletion of one stored query version, below the root: the CDR's own admin route. */
const STORED_DELETE = /^openehr\/v1\/admin\/query\/[^/]+\/[^/]+$/;

/** The cohort count of each step: the problem alone, then with a result over it. */
const COHORT_COUNT = 'SELECT COUNT(DISTINCT e/ehr_id/value) AS n FROM EHR e';

/** The cohort query below the root: the CDR's own extension. */
const COHORT_QUERY = 'extensions/v1/query/cohort';

/** The fixture of each query: a record's list by the archetype it names, else a count by its `WHERE`. */
function countFixture(aql: string): string {
    if (aql.startsWith('SELECT c/uid/value, c/name/value, c/context/start_time/value') && aql.endsWith('LIMIT 200'))
        return 'marks-compositions.json';
    if (aql.includes('c/archetype_details/template_id/value, v/commit_audit')) return 'directory-compositions.json';
    if (aql.startsWith('SELECT e/ehr_id/value AS ehr')) return 'aql-run.json';
    // The query builder's runs span every EHR; a record's list narrowed by a template names its own.
    if (aql.includes('c/archetype_details/template_id/value = $template') && !aql.includes('$ehr_id'))
        return 'stored-query-run.json';
    if (aql.startsWith('SELECT c/uid/value, c/name/value, c/context/start_time')) return 'tag-compositions.json';
    if (aql.startsWith('SELECT v/uid/value, c/name/value')) return 'contribution-names.json';
    if (aql.startsWith('SELECT DISTINCT c/archetype_details')) return 'record-templates.json';
    if (aql.startsWith('SELECT DISTINCT c/composer')) return 'record-composers.json';
    if (aql.includes('c/archetype_details/template_id/value, c/composer/name')) return 'record-compositions.json';
    if (aql.startsWith('SELECT COUNT(c/uid/value)') && aql.includes('$ehr_id')) return 'count-record-compositions.json';
    if (aql.includes('problem_diagnosis')) return 'record-problems.json';
    if (aql.includes('laboratory_test_analyte')) return 'record-results.json';
    for (const [archetype, vital] of VITALS) if (aql.includes(archetype)) return `vital-${vital}.json`;
    if (aql.includes('medication_order')) return 'record-medication.json';
    if (aql.includes('adverse_reaction_risk')) return 'record-allergies.json';
    if (aql.includes('c/composer/name')) return 'record-recent.json';
    if (aql.includes('time_created')) return 'count-ehrs-since.json';
    if (aql.includes('COMPOSITION') && aql.includes('VERSION')) return 'count-committed.json';
    if (aql.includes('COMPOSITION')) return 'count-compositions.json';
    return 'count-ehrs.json';
}

/**
 * The CDR account a Basic request names, or none. Two invented accounts draw the overview's other
 * states: `synthetic-empty` reads a CDR that holds nothing, and `synthetic-refused` has every read
 * but the sign-in check refused.
 */
function account(request: IncomingMessage): string | null {
    const header = request.headers.authorization ?? '';
    if (!header.startsWith('Basic ')) return null;
    const decoded = Buffer.from(header.slice('Basic '.length), 'base64').toString('utf8');
    return decoded.slice(0, Math.max(0, decoded.indexOf(':')));
}

/** The sign-in check of a CDR account, which every account passes. */
const SIGN_IN_CHECK = 'GET openehr/v1/definition/template/adl1.4';

/** A made-up count of the commits of the day `from` starts, lower at the weekend. */
function committedOn(from: string): number {
    const day = new Date(from);
    const weekend = day.getUTCDay() === 0 || day.getUTCDay() === 6;
    return 2100 + ((day.getUTCDate() * 37) % 600) - (weekend ? 900 : 0);
}

/** The ITI-81 search, below the root. */
const AUDIT_EVENTS = 'fhir/r4/AuditEvent';

/**
 * The invented audit records, newest first: minutes before now, principal, ITS-REST operation,
 * action, outcome and the subject id the record names, if any.
 */
const AUDITED: [number, string, string, string, string, string | null][] = [
    [3, 'sam@acme.example', 'ehr_status_update', 'U', '0', 'SYN-000-4821'],
    [4, 'sam@acme.example', 'composition_get', 'R', '0', 'SYN-000-4821'],
    [9, 'svc-lab-interface', 'composition_create', 'C', '0', 'SYN-000-1177'],
    [16, 'casey@acme.example', 'ehr_get', 'R', '4', 'SYN-000-9034'],
    [22, 'svc-ferrotask', 'query_aql_post', 'E', '0', null],
    [
        25,
        'maximiliane.vandenbergh-oosterhuis@regional-hospital-group.acme.example',
        'composition_update',
        'U',
        '0',
        'SYN-000-5520',
    ],
    [31, 'sam@acme.example', 'ehr_status_get', 'R', '0', 'SYN-000-1177'],
    [40, 'unknown-client', 'ehr_get', 'R', '8', null],
    [52, 'svc-lab-interface', 'composition_create', 'C', '0', 'SYN-000-9034'],
    [64, 'casey@acme.example', 'directory_get', 'R', '0', 'SYN-000-5520'],
    [
        75,
        'svc-regional-laboratory-results-interface-production@integration.acme-hospital.example',
        'composition_create',
        'C',
        '0',
        'SYN-000-1177',
    ],
];

/** A searchset of the invented audit records the search's `outcome`, `action` and `agent` keep. */
function auditBundle(search: URLSearchParams) {
    const outcomes = search.get('outcome')?.split(',');
    const action = search.get('action');
    const agent = search.get('agent');
    const now = Date.now();
    const entry = AUDITED.filter(
        ([, who, , act, outcome]) =>
            (!outcomes || outcomes.includes(outcome)) && (!action || act === action) && (!agent || who === agent),
    ).map(([minutes, who, operation, act, outcome, subject], index) => ({
        resource: {
            resourceType: 'AuditEvent',
            type: { system: 'http://terminology.hl7.org/CodeSystem/audit-event-type', code: 'rest' },
            subtype: [{ system: 'urn:openehr:its-rest:operation', code: operation }],
            action: act,
            recorded: new Date(now - minutes * 60_000).toISOString(),
            outcome,
            agent: [{ who: { display: who }, requestor: true }],
            source: { observer: { display: 'cdr.example.org' } },
            entity: [
                {
                    type: { code: 'XrequestId' },
                    what: { identifier: { value: `req-${(0x6d02b7e1 - index * 7919).toString(16)}` } },
                },
                ...(subject
                    ? [
                          {
                              type: { code: '1' },
                              role: { code: '1' },
                              what: { identifier: { system: 'urn:oid:2.999.7.1', value: subject } },
                          },
                      ]
                    : []),
            ],
        },
    }));
    return { resourceType: 'Bundle', type: 'searchset', total: entry.length, entry };
}
/** The full status document of the CDR's management surface, on the API's origin. */
const MANAGEMENT_STATUS = '/management/status';

/** Where the CDR serves its patient list, below the root. */
const PATIENT_LIST = 'extensions/v1/admin/patient-list';

/** Where the CDR checks an EHR Extract before its import, below the root: a file naming the
 * invented template `Invented.Absent.v1` is answered with a missing template and an invalid
 * composition. */
const IMPORT_CHECK = 'extensions/v1/message/import-check';

/** A UCUM unit's term, below the root, read with the attributes it names. */
const UCUM_TERM = /^extensions\/v1\/terminology\/http:%2F%2Funitsofmeasure\.org\/term\/(.+)$/;

/** The print symbols the stub's terminology answers, as FerroTERM answers UCUM `$lookup`; any other
 * unit is unknown to it, so the page keeps its code. */
const PRINT_SYMBOLS: Record<string, string> = { 'mm[Hg]': 'mm\u00a0Hg', Cel: '°C' };

/** The access-delay register, below the root: a hold is recorded. */
const ACCESS_DELAY = 'openehr/v1/admin/access-delay';

/** The legal marks' registers below the root, each read from its fixture. */
const MARKS = new Map([
    ['openehr/v1/admin/restriction', 'marks-restrictions.json'],
    ['openehr/v1/admin/research-objection', 'marks-objection.json'],
    ['openehr/v1/admin/access-delay', 'marks-delays.json'],
    ['openehr/v1/admin/retention/anchor', 'marks-anchor.json'],
    ['openehr/v1/admin/retention/hold', 'marks-holds.json'],
]);

/** The legal marks' writes below the root, each recorded with no body in answer. */
const MARK_WRITES = new Set([
    'openehr/v1/admin/restriction',
    'openehr/v1/admin/restriction/lift',
    'openehr/v1/admin/research-objection',
    'openehr/v1/admin/access-delay/release',
]);

/** An EHR the Admin API deletes, below the root. */
const ADMIN_EHR = /^openehr\/v1\/admin\/ehr\/[0-9a-f-]+$/;

/** An EHR's access settings, below the root. */
const EHR_ACCESS = /^extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access$/;

/** The revision history of an EHR's access settings, below the root. */
const EHR_ACCESS_HISTORY = /^extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/revision_history$/;

/** A record's item tags, below the root. */
/** The read of the status of an EHR, below the root (ITS-REST 1.1.0 EHR API). */
const RECORD = /^openehr\/v1\/ehr\/([0-9a-f-]{36})\/ehr_status$/;

/** An invented record the stub refuses the user, as a CDR does without a care relationship. */
const REFUSED_EHR = 'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';

/** An invented record whose processing is restricted (GDPR Art. 18), which the stub refuses at every read. */
const RESTRICTED_EHR = '5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368';

/** An invented record with more problems than the viewer reads, none of them active. */
const LONG_EHR = '0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034';

/** The answer to the problem list of `LONG_EHR`: 201 resolved problems, one more than the viewer reads. */
function manyProblems(): string {
    const list = JSON.parse(readFileSync(new URL('record-problems.json', fixtures), 'utf8')) as {
        columns: unknown[];
        rows: (string | null)[][];
    };
    const resolved = list.rows.filter((row) => row.at(-1) !== null);
    const rows = Array.from({ length: 201 }, (_, index) => {
        const uid = `4d5e6f7a-0000-4d5e-9f0a-${String(index).padStart(12, '0')}::example.cdr::1`;
        return [uid, ...(resolved[index % resolved.length] ?? []).slice(1)];
    });
    return JSON.stringify({ ...list, rows });
}

const TAGS = /^openehr\/v1\/ehr\/[0-9a-f-]+\/tags$/;

/** The item tags of a composition or the status, below the root. */
const TARGET_TAGS = /^openehr\/v1\/ehr\/[0-9a-f-]+\/(composition|ehr_status)\/[^/]+\/tags$/;

/** The item tags under one key of a composition or the status, below the root. */
const TAG_KEY = /^openehr\/v1\/ehr\/[0-9a-f-]+\/(composition|ehr_status)\/[^/]+\/tags\/[^/]+$/;

/** The care relationships of a subject, below the root. */
const CARE = 'extensions/v1/care_relationship';

/** An EHR's status, below the root. */
const EHR_STATUS = /^openehr\/v1\/ehr\/[0-9a-f-]+\/ehr_status$/;

/** A record's contribution list, below the root: the CDR's own extension. */
const CONTRIBUTIONS = /^extensions\/v1\/ehr\/[0-9a-f-]+\/contribution$/;

/** One contribution, below the root: the status change, else a composition. */
const CONTRIBUTION = /^openehr\/v1\/ehr\/[0-9a-f-]+\/contribution\/(.+)$/;

/** The invented status change, the one contribution that commits no composition. */
const STATUS_CHANGE = 'f4d8a0b1-2c3d-4e5f-8a9b-0c1d2e3f02ac';

/** A record's access log, below the root: the draft access log package's resource. */
const ACCESS_LOG = /^openehr\/v1\/ehr\/[0-9a-f-]+\/access_log$/;

/** One record of a record's access log, below the root. */
const ACCESS_LOG_RECORD = /^openehr\/v1\/ehr\/[0-9a-f-]+\/access_log\/(.+)$/;

/** A coded value of the access log. */
function coded(terminology: string, code: string, value: string) {
    return {
        _type: 'DV_CODED_TEXT',
        value,
        defining_code: { terminology_id: { value: terminology }, code_string: code },
    };
}

/** The `access action` terms the invented log uses, by code. */
const LOG_ACTIONS: Record<string, [string, string]> = {
    R: ['HL7_AuditEventAction', 'read'],
    C: ['HL7_AuditEventAction', 'create'],
    U: ['HL7_AuditEventAction', 'update'],
};

/**
 * The invented accesses, newest first: hours before now, accessor (or `self` for the person),
 * accessor kind, role, action, the template reached (`EHR` for the whole record), outcome and an
 * exceptional ground.
 */
const ACCESSED: [number, string, string, string, string, string, string, string][] = [
    [2, 'Sam Example', 'person', 'Nurse, Ward 4', 'R', 'example.vital_signs.v1', 'granted', ''],
    [3, 'Sam Example', 'person', 'Nurse, Ward 4', 'C', 'example.vital_signs.v1', 'granted', ''],
    [4, 'City Lab', 'system', 'Laboratory interface', 'C', 'example.laboratory_results.v1', 'granted', ''],
    [
        15,
        'Dr Robin Test',
        'person',
        'Physician, Cardiology',
        'R',
        'example.medication_list.v1',
        'granted',
        'justification',
    ],
    [28, 'Dr Pat Example', 'person', 'Physician, Ward 4', 'U', 'example.admission_note.v1', 'granted', ''],
    [42, 'Dr Alex Mock', 'person', 'Physician, Emergency department', 'R', 'EHR', 'granted', 'emergency'],
    [44, 'Casey Demo', 'person', 'Administrative staff', 'R', 'EHR', 'refused', ''],
    [70, 'self', 'datasubject', '', 'R', 'ACCESS_LOG_RECORD', 'granted', ''],
];

/** The log page of the invented accesses, dated back from now so the window always holds them. */
function accessLogPage() {
    const base = JSON.parse(readFileSync(new URL('access-log-entry.json', fixtures), 'utf8')) as Record<
        string,
        unknown
    >;
    const now = Date.now();
    const entries = ACCESSED.map(([hours, who, kind, role, action, reached, outcome, ground], index) => {
        const [terminology, rubric] = LOG_ACTIONS[action] ?? ['HL7_AuditEventAction', 'read'];
        const subject = who === 'self';
        const item =
            reached === 'EHR' || reached === 'ACCESS_LOG_RECORD'
                ? { _type: 'ACCESSED_ITEM', rm_type: reached, was_delivered: outcome === 'granted' }
                : {
                      _type: 'ACCESSED_ITEM',
                      rm_type: 'COMPOSITION',
                      template_id: { _type: 'TEMPLATE_ID', value: reached },
                      was_delivered: true,
                  };
        return {
            ...base,
            uid: { _type: 'HIER_OBJECT_ID', value: `0193f1a2-7c1e-7b4a-9f00-${String(index).padStart(12, '0')}` },
            time_recorded: { _type: 'DV_DATE_TIME', value: new Date(now - hours * 3_600_000).toISOString() },
            action: coded(terminology, action, rubric),
            outcome: { _type: 'ACCESS_OUTCOME', result: coded('openehr_access', outcome, outcome) },
            accessor: {
                _type: 'ACCESSOR',
                kind: subject
                    ? coded('HL7_SecurityRoleType', 'datasubject', 'subject of care')
                    : coded('openehr_access', kind, kind),
                party: subject ? { _type: 'PARTY_SELF' } : { _type: 'PARTY_IDENTIFIED', name: who },
                ...(role ? { roles: [coded('local', 'role', role)] } : {}),
            },
            items: [item],
            authorisations: ground
                ? [{ _type: 'ACCESS_AUTHORISATION', kind: coded('openehr_access', ground, ground) }]
                : undefined,
        };
    });
    return { offset: 0, fetch: 1000, entries };
}

/** The invented contributions, newest first: hours before now, committer and change type. */
const CONTRIBUTED: [number, string, string][] = [
    [2, 'Sam Example', 'creation'],
    [3, 'City Lab', 'modification'],
    [5, 'Lee Sample', 'creation'],
    [16, 'Lee Sample', 'creation'],
    [27, 'Dr Pat Example', 'amendment'],
    [40, 'Dr Pat Example', 'modification'],
    [42, 'Dr Pat Example', 'creation'],
    [44, 'Radiology', 'creation'],
    [45, 'City Lab', 'creation'],
    [400, 'Sam Example', 'modification'],
];

/** The change type codes of the openEHR terminology, by rubric. */
const CHANGE_CODES: Record<string, string> = { creation: '249', amendment: '250', modification: '251' };

/** The list page of the invented contributions, dated back from now so the window always holds them. */
function contributionPage() {
    const now = Date.now();
    const rows = CONTRIBUTED.map(([hours, committer, rubric], index) => ({
        uid:
            index === CONTRIBUTED.length - 1
                ? STATUS_CHANGE
                : `${String(index).padStart(8, '0')}-4a5b-4c6d-8e7f-90a1b2c3a4b1`,
        time_committed: new Date(now - hours * 3_600_000).toISOString(),
        committer,
        inserted_by_person: false,
        change_type: CHANGE_CODES[rubric] ?? '253',
        change_type_rubric: rubric,
    }));
    return { rows, total: rows.length };
}

/** An EHR, below the root. */
const EHR = /^openehr\/v1\/ehr\/[0-9a-f-]+$/;

/** An ADL 1.4 operational template, below the root: every one is answered with the corpus's CKM vital signs. */
const TEMPLATE = /^openehr\/v1\/definition\/template\/adl1\.4\/.+$/;

/** The CKM vital signs operational template of the corpus. */
const VITAL_SIGNS = new URL('../../../../corpus/templates/ckm/vital-signs.opt', import.meta.url);

/** The prescription template, whose elements take several kinds of value; any template named for one. */
const PRESCRIPTION = new URL('../../../../corpus/templates/ckm/eprescription-fhir.opt', import.meta.url);

/** A new composition of an EHR, below the root. */
const NEW_COMPOSITION = /^openehr\/v1\/ehr\/[0-9a-f-]+\/composition$/;

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** Whether `document`, in FLAT or canonical JSON, holds the refused magnitude. */
function isRefused(document: unknown): boolean {
    if (document === REFUSED_MAGNITUDE) return true;
    return typeof document === 'object' && document !== null && Object.values(document).some(isRefused);
}

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** Each saved version of a composition by its id, so a page that opens it again reads what was sent. */
const savedVersions = new Map<string, unknown>();

/** The id of the version after `replaces`, an `If-Match` value. */
function nextVersion(replaces: string): string {
    const [object, system, number] = replaces.replaceAll('"', '').split('::');
    return `${object}::${system}::${Number(number) + 1}`;
}

/** The revision history of an EHR's status, below the root. */
const STATUS_HISTORY = /^openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history$/;

/** The directory of an EHR, or one version of it, below the root. */
const DIRECTORY = /^openehr\/v1\/ehr\/[0-9a-f-]+\/directory(\/[^/]+)?$/;

/** The versions of an EHR's directory, below the root. */
const DIRECTORY_HISTORY = /^extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_directory\/revision_history$/;

/** A composition's revision history, below the root. */
const REVISIONS = /^openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/revision_history$/;

/** A version of a composition, below the root: version 1 is the invented base, any other the second. */
const VERSION = /^openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)$/;

/** A composition in the format its `Accept` names, below the root. */
const COMPOSITION = /^openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/.+$/;

/** An invented composition in each format but canonical JSON, by its media type. */
const documents = new Map<string, string>([
    [
        'application/xml',
        '<composition archetype_node_id="openEHR-EHR-COMPOSITION.encounter.v1"><name><value>Vital signs</value></name></composition>',
    ],
    [
        'application/openehr.wt.flat+json',
        '{"vital_signs2/body_temperature/any_event:0/temperature|magnitude":37.2,"vital_signs2/body_temperature/any_event:0/temperature|units":"Cel","vital_signs2/composer|name":"Synthetic Clinician"}',
    ],
    [
        'application/openehr.wt.structured+json',
        '{"vital_signs":{"pulse":[{"rate":[{"|magnitude":104,"|units":"/min"}]}]}}',
    ],
]);

/** What the viewer asks the patient list for. */
type PatientQuery = {
    name?: string;
    birth_date?: string;
    ehr_id?: string;
    subject_id?: string;
    needs_attention?: boolean;
    committed_since?: string;
    compositions_over?: number;
    offset: number;
    limit: number;
};

/** One invented patient of the fixture. */
type Patient = {
    ehr_id: string;
    subject_id?: string;
    name?: string;
    birth_date?: string;
    is_queryable: boolean;
    is_modifiable: boolean;
    compositions: number;
    last_committed: string | null;
};

/** The page of the invented patients `query` finds, as the CDR answers it. */
function patientPage(query: PatientQuery) {
    const all = (
        JSON.parse(readFileSync(new URL('patients.json', fixtures), 'utf8')) as { patients: Patient[] }
    ).patients.filter(
        (patient) =>
            (!query.name || (patient.name ?? '').toLowerCase().includes(query.name.toLowerCase())) &&
            (!query.birth_date || patient.birth_date === query.birth_date) &&
            (!query.ehr_id || patient.ehr_id === query.ehr_id) &&
            (!query.subject_id || (patient.subject_id ?? '').slice(-4) === query.subject_id.slice(-4)) &&
            (!query.needs_attention || !(patient.is_queryable && patient.is_modifiable)) &&
            (!query.committed_since ||
                (patient.last_committed !== null && patient.last_committed >= query.committed_since)) &&
            (query.compositions_over === undefined || patient.compositions > query.compositions_over),
    );
    return { patients: all.slice(query.offset, query.offset + query.limit), total: all.length };
}

/** A party of the demographic store, below the root: a role from `roles.json`, else a party of the list. */
const DEMOGRAPHIC = /^openehr\/v1\/demographic\/(person|organisation|group|agent|role)\/([0-9a-f-]+)$/;

/** One party of the invented list, as much of it as the stub reads. */
type Party = {
    _type: string;
    uid: { value: string };
    identities: { details: { items?: { value?: { value?: string } }[] } }[];
    relationships?: { target: { id: { value: string } } }[];
};

/** The invented parties a party query keeps: its root class, a name part and whether one has a relationship. */
function partyPage(aql: string, parameters: Record<string, string>) {
    const set = JSON.parse(readFileSync(new URL('parties.json', fixtures), 'utf8')) as {
        columns: unknown[];
        rows: [Party][];
    };
    const root = /CONTAINS (\w+) p|FROM (\w+) p/.exec(aql);
    const kind = root?.[1] ?? root?.[2] ?? 'PARTY';
    const part = (parameters.name ?? '').replaceAll('*', '').toLowerCase();
    // A party page names its party, the parties that point to it and those it points to by their ids.
    const ids = Object.entries(parameters)
        .filter(([key]) => key === 'uid' || /^p\d+$/.test(key))
        .map(([, value]) => value.replace('::*', ''));
    if (ids.length > 0 || parameters.party) {
        const named = set.rows.filter(([party]) =>
            parameters.party
                ? (party.relationships ?? []).some((relationship) => relationship.target.id.value === parameters.party)
                : ids.some((id) => party.uid.value.startsWith(`${id}::`)),
        );
        // The access policy names its parties from their own fixture.
        const policy = JSON.parse(readFileSync(new URL('named-parties.json', fixtures), 'utf8')) as Record<
            string,
            { rows: [Party][] }
        >;
        return { columns: set.columns, rows: [...named, ...ids.flatMap((id) => policy[id]?.rows ?? [])] };
    }
    const rows = set.rows.filter(([party]) => {
        const words = (party.identities[0]?.details.items ?? []).map((item) => item.value?.value ?? '').join(' ');
        return (
            (kind === 'PARTY' || party._type === kind) &&
            (part === '' || words.toLowerCase().includes(part)) &&
            (!aql.includes('EXISTS p/relationships') || (party.relationships ?? []).length > 0)
        );
    });
    if (aql.startsWith('SELECT COUNT')) {
        const narrowed = kind !== 'PARTY' || part !== '' || aql.includes('EXISTS');
        return { columns: [{ name: 'count' }], rows: [[narrowed ? rows.length : 1206]] };
    }
    return { columns: set.columns, rows };
}

/** The invented party `uid` of `kind`: a role, a party of the list or a carer, or none. */
function demographicParty(kind: string, uid: string): unknown {
    if (kind === 'role' && uid.startsWith(POLICY_ROLE)) {
        const roles = JSON.parse(readFileSync(new URL('grant-roles.json', fixtures), 'utf8')) as { rows: [Party][] };
        return roles.rows.map(([role]) => role).find((role) => role.uid.value.startsWith(`${uid}::`));
    }
    if (kind === 'role') {
        return (JSON.parse(readFileSync(new URL('roles.json', fixtures), 'utf8')) as Record<string, unknown>)[uid];
    }
    const set = JSON.parse(readFileSync(new URL('parties.json', fixtures), 'utf8')) as { rows: [Party][] };
    const party = set.rows.map(([row]) => row).find((one) => one.uid.value.startsWith(`${uid}::`));
    if (party || !['person', 'group', 'organisation'].includes(kind)) return party;
    // The carers of `care-relationships.json` stand outside the party list.
    const carer = JSON.parse(readFileSync(new URL(`carer-${kind}.json`, fixtures), 'utf8')) as Party;
    return carer.uid.value.startsWith(`${uid}::`) ? carer : undefined;
}

/** The versions of a party, below the root (ITS-REST 1.1.0 Demographic API). */
const PARTY_HISTORY = /^openehr\/v1\/demographic\/versioned_party\/([0-9a-f-]+)\/revision_history$/;

/** The roles of the invented access policy, whose ids open with this. */
const POLICY_ROLE = '3c00cc00-';

/** The fixture of a register's count or newest commit, by the class the query reads. */
function registerAnswer(aql: string): unknown {
    const register = / ROLE r/.test(aql) ? 'professionals' : / GROUP g/.test(aql) ? 'careUnits' : 'agents';
    const all = JSON.parse(readFileSync(new URL('registers.json', fixtures), 'utf8')) as Record<
        string,
        { count: unknown; newest: unknown }
    >;
    return aql.startsWith('SELECT COUNT') ? all[register]?.count : all[register]?.newest;
}

/** The answer to a query of the access policy's pages, or none for any other query. */
function accessAnswer(aql: string): unknown {
    if (aql.startsWith('SELECT DISTINCT r FROM ROLE r CONTAINS CAPABILITY')) {
        return JSON.parse(readFileSync(new URL('grant-roles.json', fixtures), 'utf8'));
    }
    if (aql.startsWith('SELECT DISTINCT a FROM AGENT a')) {
        return JSON.parse(readFileSync(new URL('grant-agents.json', fixtures), 'utf8'));
    }
    if (aql.includes('FROM PARTY_RELATIONSHIP r') && aql.includes("'acts_for'")) {
        return JSON.parse(readFileSync(new URL('acts-for.json', fixtures), 'utf8'));
    }
    if (/ (ROLE r|GROUP g|AGENT a)( |$)/.test(aql) && !aql.includes('CAPABILITY')) return registerAnswer(aql);
    return null;
}

/** The body of `request`, read whole. */
async function body(request: IncomingMessage): Promise<string> {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk as Buffer);
    return Buffer.concat(chunks).toString('utf8');
}

const server = createServer((request, response) => {
    void (async () => {
        const url = new URL(request.url ?? '/', BASE);
        if (request.method === 'GET' && url.pathname === '/up') {
            response.writeHead(204);
            response.end();
            return;
        }
        const below = url.pathname.startsWith(ROOT) ? url.pathname.slice(ROOT.length) : null;
        const headers = { 'content-type': 'application/json', 'cache-control': 'no-store' };
        if (request.method === 'GET' && url.pathname === MANAGEMENT_STATUS) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('full-status.json', fixtures)));
            return;
        }
        const who = account(request);
        if (who === 'synthetic-refused' && `${request.method} ${below}` !== SIGN_IN_CHECK) {
            response.writeHead(503, headers);
            response.end(JSON.stringify({ message: 'the stub CDR refuses this account' }));
            return;
        }
        if (who === 'synthetic-empty' && below !== 'status' && `${request.method} ${below}` !== SIGN_IN_CHECK) {
            response.writeHead(200, headers);
            response.end(
                below === 'openehr/v1/query/aql'
                    ? JSON.stringify({ columns: [{ name: 'count' }], rows: [[0]] })
                    : below === PATIENT_LIST
                      ? JSON.stringify({ patients: [], total: 0 })
                      : JSON.stringify([]),
            );
            return;
        }
        const ucum = request.method === 'GET' ? UCUM_TERM.exec(below ?? '') : null;
        if (ucum?.[1]) {
            const code = decodeURIComponent(ucum[1]);
            const symbol = PRINT_SYMBOLS[code];
            if (symbol === undefined || !url.searchParams.getAll('attribute').includes('printSymbol')) {
                response.writeHead(404, headers);
                response.end(JSON.stringify({ message: 'unknown term' }));
                return;
            }
            response.writeHead(200, headers);
            response.end(
                JSON.stringify({
                    terminology_id: 'http://unitsofmeasure.org',
                    terms: { [code]: { code, text: code, attributes: { printSymbol: symbol } } },
                }),
            );
            return;
        }
        if (request.method === 'POST' && below === IMPORT_CHECK) {
            const missing = (await body(request)).includes('Invented.Absent.v1');
            response.writeHead(200, headers);
            response.end(
                readFileSync(new URL(missing ? 'extract-check-missing.json' : 'extract-checked.json', fixtures)),
            );
            return;
        }
        if (request.method === 'GET' && below === AUDIT_EVENTS) {
            response.writeHead(200, { ...headers, 'content-type': 'application/fhir+json' });
            response.end(JSON.stringify(auditBundle(url.searchParams)));
            return;
        }
        if (request.method === 'POST' && below === PATIENT_LIST) {
            response.writeHead(200, headers);
            response.end(JSON.stringify(patientPage(JSON.parse(await body(request)) as PatientQuery)));
            return;
        }
        const register = below === null ? undefined : MARKS.get(below);
        if (request.method === 'GET' && register) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL(register, fixtures)));
            return;
        }
        if (request.method === 'POST' && below !== null && MARK_WRITES.has(below)) {
            await body(request);
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }

        const stored = below === null ? null : STORED_QUERY.exec(below);
        if (request.method === 'GET' && stored) {
            const name = decodeURIComponent(stored[1] ?? '').toLowerCase();
            const versions = (
                JSON.parse(readFileSync(new URL('stored-query.json', fixtures), 'utf8')) as { name: string }[]
            ).filter((query) => query.name.toLowerCase().startsWith(name));
            response.writeHead(200, headers);
            response.end(JSON.stringify(versions));
            return;
        }
        if (request.method === 'PUT' && stored) {
            await body(request);
            response.writeHead(200, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'POST' && below !== null && STORED_RUN.test(below)) {
            await body(request);
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('stored-query-run.json', fixtures)));
            return;
        }
        if (request.method === 'DELETE' && below !== null && STORED_DELETE.test(below)) {
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'POST' && below === ACCESS_DELAY) {
            await body(request);
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'DELETE' && below !== null && ADMIN_EHR.test(below)) {
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'GET' && below !== null && REVISIONS.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('revision-history.json', fixtures)));
            return;
        }
        const version = below === null ? null : VERSION.exec(below);
        if (request.method === 'GET' && version) {
            const uid = decodeURIComponent(version[1] ?? '');
            const file = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
            const stored = readFileSync(new URL(file, fixtures), 'utf8');
            const saved = savedVersions.get(uid);
            response.writeHead(200, headers);
            response.end(saved === undefined ? stored : JSON.stringify({ ...JSON.parse(stored), data: saved }));
            return;
        }
        const ehr = request.method === 'GET' && below !== null ? RECORD.exec(below) : null;
        if (ehr) {
            if (ehr[1] === RESTRICTED_EHR) {
                response.writeHead(403, { ...headers, 'content-type': 'application/problem+json' });
                response.end(
                    JSON.stringify({
                        type: 'https://example.org/problems/processing-restricted',
                        title: 'Processing of this record is restricted',
                        status: 403,
                    }),
                );
                return;
            }
            // The access policy of the invented CDR admits a treatment with a reason, and no emergency.
            const admitted = request.headers['x-purpose-of-use'] === 'TREAT' && request.headers['x-access-reason'];
            const refused = ehr[1] === REFUSED_EHR && !admitted;
            response.writeHead(refused ? 403 : 200, headers);
            response.end(
                refused
                    ? JSON.stringify({
                          title: 'Forbidden',
                          status: 403,
                          detail: 'access denied: refused-no-care-relationship',
                          refusal: 'refused-no-care-relationship',
                      })
                    : readFileSync(new URL('ehr-status.json', fixtures)),
            );
            return;
        }
        if (request.method === 'GET' && below !== null && TAGS.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('tags.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below !== null && TARGET_TAGS.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('target-tags.json', fixtures)));
            return;
        }
        if (
            below !== null &&
            ((request.method === 'PUT' && TARGET_TAGS.test(below)) ||
                (request.method === 'DELETE' && TAG_KEY.test(below)))
        ) {
            await body(request);
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'GET' && below !== null && COMPOSITION.test(below)) {
            const accept = request.headers.accept ?? '';
            const document = documents.get(accept);
            response.writeHead(document ? 200 : 406, { 'content-type': accept, 'cache-control': 'no-store' });
            response.end(document ?? '');
            return;
        }
        if (request.method === 'GET' && below !== null && TEMPLATE.test(below)) {
            response.writeHead(200, { 'content-type': 'application/xml', 'cache-control': 'no-store' });
            response.end(readFileSync(below.includes('prescription') ? PRESCRIPTION : VITAL_SIGNS));
            return;
        }
        if (request.method === 'POST' && below !== null && NEW_COMPOSITION.test(below)) {
            if (isRefused(JSON.parse(await body(request)))) {
                response.writeHead(422, headers);
                response.end(JSON.stringify({ message: 'the template refuses the composition' }));
                return;
            }
            response.writeHead(201, { etag: `W/"${CREATED}"`, 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'PUT' && below !== null && COMPOSITION.test(below)) {
            const document: unknown = JSON.parse(await body(request));
            if (isRefused(document)) {
                response.writeHead(412, headers);
                response.end(JSON.stringify({ message: 'a newer version of the composition is saved' }));
                return;
            }
            const saved = nextVersion(request.headers['if-match'] ?? '');
            savedVersions.set(saved, document);
            response.writeHead(204, { etag: `"${saved}"`, 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'PUT' && below !== null && (EHR_STATUS.test(below) || EHR_ACCESS.test(below))) {
            await body(request);
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'GET' && below !== null && CONTRIBUTIONS.test(below)) {
            response.writeHead(200, headers);
            response.end(JSON.stringify(contributionPage()));
            return;
        }
        if (request.method === 'GET' && below !== null && ACCESS_LOG.test(below)) {
            response.writeHead(200, headers);
            response.end(JSON.stringify(accessLogPage()));
            return;
        }
        if (request.method === 'GET' && below !== null && ACCESS_LOG_RECORD.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('access-log-entry.json', fixtures)));
            return;
        }
        const contribution = below === null ? null : CONTRIBUTION.exec(below);
        if (request.method === 'GET' && contribution) {
            const status = contribution[1] === STATUS_CHANGE;
            response.writeHead(200, headers);
            response.end(
                readFileSync(new URL(status ? 'contribution-status.json' : 'contribution-composition.json', fixtures)),
            );
            return;
        }
        if (request.method === 'GET' && below !== null && DIRECTORY_HISTORY.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('directory-history.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below !== null && DIRECTORY.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('directory.json', fixtures)));
            return;
        }
        if (request.method === 'PUT' && below !== null && DIRECTORY.test(below)) {
            await body(request);
            response.writeHead(204, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'GET' && below !== null && STATUS_HISTORY.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('ehr-status-history.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below !== null && EHR.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('ehr.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below === CARE) {
            response.writeHead(200, headers);
            const relationships = JSON.parse(readFileSync(new URL('care-relationships.json', fixtures), 'utf8')) as {
                time_validity: { upper_unbounded: boolean };
            }[];
            const all = url.searchParams.get('all') === 'true';
            response.end(JSON.stringify(relationships.filter((one) => all || one.time_validity.upper_unbounded)));
            return;
        }
        if (request.method === 'GET' && below !== null && EHR_ACCESS.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('ehr-access.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below !== null && EHR_ACCESS_HISTORY.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('ehr-access-history.json', fixtures)));
            return;
        }
        if (request.method === 'GET' && below !== null && EHR_STATUS.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('ehr-status.json', fixtures)));
            return;
        }
        const history = below === null ? null : PARTY_HISTORY.exec(below);
        if (request.method === 'GET' && history?.[1]?.startsWith(POLICY_ROLE)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('role-history.json', fixtures)));
            return;
        }
        if (request.method === 'POST' && below === 'openehr/v1/demographic/role') {
            await body(request);
            response.writeHead(201, { 'cache-control': 'no-store' });
            response.end();
            return;
        }
        if (request.method === 'GET' && below !== null && PARTY_HISTORY.test(below)) {
            response.writeHead(200, headers);
            response.end(readFileSync(new URL('party-history.json', fixtures)));
            return;
        }
        const demographic = below === null ? null : DEMOGRAPHIC.exec(below);
        if (request.method === 'GET' && demographic) {
            const party = demographicParty(demographic[1] ?? '', demographic[2] ?? '');
            response.writeHead(party ? 200 : 404, headers);
            response.end(JSON.stringify(party ?? { message: 'the stub CDR holds no such party' }));
            return;
        }
        // A write of a party answers the invented ward, which the party page then reads.
        const written =
            below === null
                ? null
                : /^openehr\/v1\/demographic\/(person|organisation|group|agent|role)(\/[0-9a-f-]+)?$/.exec(below);
        if (written && ((request.method === 'POST' && !written[2]) || (request.method === 'PUT' && written[2]))) {
            await body(request);
            response.writeHead(request.method === 'POST' ? 201 : 200, headers);
            response.end(JSON.stringify(demographicParty('group', '1f00aa00-0000-4000-8000-000000000002')));
            return;
        }
        if (request.method === 'POST' && below === 'openehr/v1/query/aql') {
            const query = JSON.parse(await body(request)) as {
                q: string;
                query_parameters?: Record<string, string>;
            };
            // A query over one record that names no EHR is one over the population, which leaves out a
            // record that is not queryable (ITS-REST 1.1.0 docs/query/Request.md, RM EHR_STATUS).
            if (query.q.includes('$ehr_id') && request.headers['openehr-ehr-id'] !== query.query_parameters?.ehr_id) {
                response.writeHead(200, headers);
                response.end(JSON.stringify({ q: query.q, columns: [], rows: [] }));
                return;
            }
            const access = accessAnswer(query.q);
            if (access) {
                response.writeHead(200, headers);
                response.end(JSON.stringify(access));
                return;
            }
            if (/ (VERSION v CONTAINS|FROM) (PARTY|PERSON|ORGANISATION|GROUP|AGENT|ROLE) p/.test(query.q)) {
                response.writeHead(200, headers);
                response.end(JSON.stringify(partyPage(query.q, query.query_parameters ?? {})));
                return;
            }
            if (query.q.startsWith(COHORT_COUNT)) {
                const n = query.q.includes('laboratory_test_analyte') ? 38 : 412;
                response.writeHead(200, headers);
                response.end(JSON.stringify({ q: query.q, columns: [{ name: 'n', path: 'n' }], rows: [[n]] }));
                return;
            }
            const fixture = countFixture(query.q);
            const from = query.query_parameters?.from;
            response.writeHead(200, headers);
            if (fixture === 'record-problems.json' && query.query_parameters?.ehr_id === LONG_EHR) {
                response.end(manyProblems());
                return;
            }
            response.end(
                fixture === 'count-committed.json' && from
                    ? JSON.stringify({ columns: [{ name: 'count' }], rows: [[committedOn(from)]] })
                    : readFileSync(new URL(fixture, fixtures)),
            );
            return;
        }
        if (request.method === 'POST' && below === COHORT_QUERY) {
            const query = JSON.parse(await body(request)) as { q: string };
            response.writeHead(200, headers);
            response.end(
                JSON.stringify({
                    meta: { cohort: { size: 4, served_ehrs: 0, suppressed: false, definition: 'e2e' } },
                    q: query.q,
                    columns: [{ name: 'n', path: 'n' }],
                    rows: [[4]],
                }),
            );
            return;
        }
        const write = below === null ? undefined : created.get(`${request.method} ${below}`);
        if (write) {
            await body(request);
            response.writeHead(201, headers);
            response.end(readFileSync(new URL(write, fixtures)));
            return;
        }
        const fixture = below === null ? undefined : answers.get(`${request.method} ${below}`);
        if (!fixture) {
            response.writeHead(404, headers);
            response.end(JSON.stringify({ message: 'the stub CDR has no such read' }));
            return;
        }
        response.writeHead(200, headers);
        response.end(readFileSync(new URL(fixture, fixtures)));
    })();
});

server.listen(Number(new URL(BASE).port), '127.0.0.1');

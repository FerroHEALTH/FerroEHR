// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, lifecycleState, post, problem, put, read, type Answer } from '../answer.ts';
import { BRANCHED, SENDER } from '../branched.ts';
import { DRAWING, ELSEWHERE, HELD, IMAGES, LOST, NOTICED, UNOPENED } from '../images.ts';

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** The invented compositions that are not complete, each by its object id with the state of its version 2. */
const UNFINISHED: Record<string, string> = {
    '5d0c7a2e-9f31-4e68-b2a7-c4d1e8f60a35': '553',
    '6e1d8b3f-0a42-4f79-83b8-d5e2f9a71b46': '800',
};

/** A version as its `ORIGINAL_VERSION` in the invented files, as far as the stub changes it. */
type Version = { lifecycle_state: unknown; data: { name: { value: string } } };

/** Each saved version of a composition by its id, so a page that opens it again reads what was sent. */
const savedVersions = new Map<string, { data: Version['data']; state: string }>();

/** `version` in the lifecycle state `code`. */
function inState(version: Version, code: string): Version {
    return { ...version, lifecycle_state: lifecycleState(code) };
}

/** The version 2 of an unfinished composition in the state `code`, under a long name. */
function unfinished(code: string): Version {
    const version = read<Version>('composition-version-2.json');
    const name = { ...version.data.name, value: 'Vital signs of the evening round, noted at the bedside of ward B2' };
    return inState({ ...version, data: { ...version.data, name } }, code);
}

/** The id of the version after `replaces`, an `If-Match` value. */
function nextVersion(replaces: string): string {
    const [object, system, number] = replaces.replaceAll('"', '').split('::');
    return `${object}::${system}::${Number(number) + 1}`;
}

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

/** Whether `document`, in FLAT or canonical JSON, holds the refused magnitude. */
function refused(document: unknown): boolean {
    if (document === REFUSED_MAGNITUDE) return true;
    return typeof document === 'object' && document !== null && Object.values(document).some(refused);
}

/** The entry of the temperature in the template. */
const ENTRY = '/content[openEHR-EHR-OBSERVATION.body_temperature.v2]';

/** The CDR's refusal of a new composition: the value of the temperature, and a part of its entry the form does not ask. */
const notAllowed = problem({
    type: 'https://ferroehr.eu/docs/latest/using-the-api/problems.html#validation-failed',
    title: 'The content fails validation',
    status: 422,
    detail: 'the content fails validation at 2 path(s)',
    errors: [
        {
            path: `${ENTRY}/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude`,
            detail: 'out of range',
        },
        { path: `${ENTRY}/protocol[at0020]`, detail: 'a part is missing' },
    ],
});

/** The invented professional the CDR knows the signed-in user as, under another name than the token has. */
const caller = {
    party: {
        _type: 'PARTY_IDENTIFIED',
        external_ref: {
            _type: 'PARTY_REF',
            namespace: 'demographic',
            type: 'PERSON',
            id: { _type: 'HIER_OBJECT_ID', value: '3c9e7a10-5d42-4b8f-9f6a-1e2d3c4b5a69' },
        },
        name: 'Dr. Synthetic Clinician-Example van den Voorbeeldenberg',
        identifiers: [{ _type: 'DV_IDENTIFIER', issuer: 'https://login.example', id: 'user-1', type: 'oauth2' }],
    },
};

/** The revision history of the composition `object`, the oldest version first. */
function historyOf(object: string): object {
    const history = read<{ items: { version_id: { value: string } }[] }>('revision-history.json');
    const [first, second = first] = history.items;
    const versions =
        object === BRANCHED
            ? [`${SENDER}::1`, 'example.cdr::1.1.1', `${SENDER}::2`]
            : ['example.cdr::1', 'example.cdr::2'];
    return {
        ...history,
        items: versions.map((version, index) => {
            const item = index === 0 ? first : second;
            return { ...item, version_id: { ...item?.version_id, value: `${object}::${version}` } };
        }),
    };
}

/** The version `original` as this CDR answers the copy it received (RM 1.2.0 common, `IMPORTED_VERSION`). */
function received(original: ReturnType<typeof unfinished>, number: string): object {
    const text = JSON.stringify(original).replaceAll('example.cdr', SENDER);
    const item = JSON.parse(text) as { commit_audit: object };
    const committer = { _type: 'PARTY_IDENTIFIED', name: 'Dr Maximiliane-Charlotte van den Bergh-Oosterhuis' };
    const copy = read<{ commit_audit: object }>('composition-imported.json');
    const day = 18 + Number(number);
    const time = { _type: 'DV_DATE_TIME', value: `2026-12-${String(day)}T08:20:00Z` };
    return {
        ...copy,
        commit_audit: { ...copy.commit_audit, time_committed: time },
        item: { ...item, commit_audit: { ...item.commit_audit, committer } },
    };
}

/** The version id of a composition whose entries say more than their values. */
const ENTRIES = '5b6c7d8e-4f5a-4b6c-9d0e-2f3a4b5c6d7e::example.cdr::1';

/** A coded text of the openEHR terminology, or of `system`. */
function term(code: string, value: string, system = 'openehr'): object {
    const terminology = { _type: 'TERMINOLOGY_ID', value: system };
    return {
        _type: 'DV_CODED_TEXT',
        value,
        defining_code: { _type: 'CODE_PHRASE', terminology_id: terminology, code_string: code },
    };
}

/** An entry of `type` named `name`, its attributes `held`. */
function entry(type: string, name: string, archetype: string, held: object): object {
    const code = (terminology: string, value: string) => ({
        _type: 'CODE_PHRASE',
        terminology_id: { _type: 'TERMINOLOGY_ID', value: terminology },
        code_string: value,
    });
    const id = `openEHR-EHR-${type}.${archetype}`;
    return {
        _type: type,
        name: { _type: 'DV_TEXT', value: name },
        archetype_node_id: id,
        archetype_details: {
            _type: 'ARCHETYPED',
            archetype_id: { _type: 'ARCHETYPE_ID', value: id },
            rm_version: '1.1.0',
        },
        language: code('ISO_639-1', 'en'),
        encoding: code('IANA_character-sets', 'UTF-8'),
        subject: { _type: 'PARTY_SELF' },
        ...held,
    };
}

/** A tree with one element named `name`. */
function tree(name: string, value: object): object {
    const element = { _type: 'ELEMENT', name: { _type: 'DV_TEXT', value: name }, archetype_node_id: 'at0004', value };
    return {
        _type: 'ITEM_TREE',
        name: { _type: 'DV_TEXT', value: 'Tree' },
        archetype_node_id: 'at0001',
        items: [element],
    };
}

/** An observation of the pulse `rate` at one event of `type`. */
function pulse(rate: number, type: string, said: object, held: object = {}): object {
    const time = { _type: 'DV_DATE_TIME', value: '2026-12-18T10:42:00Z' };
    const event = {
        _type: type,
        name: { _type: 'DV_TEXT', value: 'Any event' },
        archetype_node_id: 'at0003',
        time,
        data: tree('Rate', { _type: 'DV_QUANTITY', magnitude: rate, units: '/min' }),
        ...said,
    };
    const name = { _type: 'DV_TEXT', value: 'History' };
    const data = { _type: 'HISTORY', name, archetype_node_id: 'at0002', origin: time, events: [event] };
    return entry('OBSERVATION', 'Pulse', 'pulse.v2', { data, ...held });
}

/** Invented entries: a foetus's pulse, a mean over a day and a cancelled medication. */
const entries = [
    pulse(
        140,
        'POINT_EVENT',
        {},
        { subject: { _type: 'PARTY_RELATED', name: 'Foetus 1', relationship: term('3', 'foetus') } },
    ),
    pulse(82, 'INTERVAL_EVENT', {
        width: { _type: 'DV_DURATION', value: 'PT24H' },
        math_function: term('146', 'mean'),
    }),
    entry('ACTION', 'Medication management', 'medication.v1', {
        time: { _type: 'DV_DATE_TIME', value: '2026-12-17T10:00:00Z' },
        ism_transition: {
            _type: 'ISM_TRANSITION',
            current_state: term('528', 'cancelled'),
            careflow_step: term('at0012', 'Medication course cancelled', 'local'),
        },
        description: tree('Medication item', { _type: 'DV_TEXT', value: 'Naproxen 250 mg' }),
    }),
];

/** An observation of the image `uri`, with its bytes when a read expands them. */
function imaging(name: string, uri: string, text: string, data?: string): object {
    const code = (terminology: string, value: string) => ({
        _type: 'CODE_PHRASE',
        terminology_id: { _type: 'TERMINOLOGY_ID', value: terminology },
        code_string: value,
    });
    const image = {
        _type: 'DV_MULTIMEDIA',
        media_type: code('IANA_media-types', 'image/png'),
        size: 48213,
        uri: { _type: 'DV_URI', value: uri },
        alternate_text: text,
        ...(data === undefined ? {} : { data }),
    };
    const time = { _type: 'DV_DATE_TIME', value: '2026-12-18T10:42:00Z' };
    const event = {
        _type: 'POINT_EVENT',
        name: { _type: 'DV_TEXT', value: 'Any event' },
        archetype_node_id: 'at0003',
        time,
        data: tree('Image', image),
    };
    const history = { _type: 'DV_TEXT', value: 'History' };
    const held = { _type: 'HISTORY', name: history, archetype_node_id: 'at0002', origin: time, events: [event] };
    return entry('OBSERVATION', name, 'imaging_exam_result.v1', { data: held });
}

/** The entries of the composition with images, as a read gives them that expands them or not. */
const imaged = (expanded: boolean) => [
    imaging('Chest', HELD, 'Chest, front view', expanded ? DRAWING : undefined),
    imaging('Left hand', LOST, 'Left hand, from above'),
    imaging('Right knee', NOTICED, 'Right knee, from the side'),
    imaging('Left foot', ELSEWHERE, 'Left foot, from above'),
    imaging('Skull', UNOPENED, 'Skull, from the side', expanded ? DRAWING : undefined),
];

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get('extensions/v1/access/caller', json(caller)),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/composition\/([^/]+)\/notices/, ({ parts }) => {
        const uid = decodeURIComponent(parts[0] ?? '');
        const notices = uid === IMAGES ? [{ kind: 'image-missing', counted: true, uri: NOTICED }] : [];
        return json({ version_uid: uid, notices });
    }),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/([^/]+)/, ({ accept, parts }) => {
        if (decodeURIComponent(parts[0] ?? '') === IMAGES) {
            const { data } = read<{ data: object }>('composition-version-1.json');
            return { ...json({ ...data, content: imaged(true) }), headers: { 'ferroehr-notices': 'image-missing=2' } };
        }
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // A saved version is what was sent, version 1 the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) => {
        const uid = parts[0] ?? '';
        const invented = new Map([
            [ENTRIES, entries],
            [IMAGES, imaged(false)],
        ]).get(decodeURIComponent(uid));
        if (invented) {
            const version = read<{ data: object }>('composition-version-1.json');
            return json({ ...version, data: { ...version.data, content: invented } });
        }
        const name = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
        const [, system, number] = decodeURIComponent(uid).split('::');
        // The change made here follows the version that was received.
        if (number === '1.1.1') {
            const change = read<{ preceding_version_uid: object }>(name);
            const before = { ...change.preceding_version_uid, value: `${BRANCHED}::${SENDER}::1` };
            return json({ ...change, preceding_version_uid: before });
        }
        if (system === SENDER) return json(received(read<Version>(name), number ?? '1'));
        const saved = savedVersions.get(uid);
        if (saved) return json(inState({ ...read<Version>(name), data: saved.data }, saved.state));
        const state = UNFINISHED[uid.split('::')[0] ?? ''];
        return state === undefined ? fixture(name) : json(unfinished(state));
    }),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/([0-9a-f-]+)\/revision_history/, ({ parts }) =>
        json(historyOf(parts[0] ?? '')),
    ),
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition/, (asked) =>
        refused(JSON.parse(asked.body)) ? notAllowed : { status: 201, headers: { etag: `W/"${CREATED}"` } },
    ),
    put(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ body, ifMatch, lifecycle }) => {
        const document = JSON.parse(body) as Version['data'];
        if (refused(document)) return json({ message: 'a newer version of the composition is saved' }, 412);
        const saved = nextVersion(ifMatch);
        // ITS-REST 1.1.0 overview: a write that names no state makes a complete version.
        savedVersions.set(saved, { data: document, state: lifecycle || '532' });
        return { ...done, headers: { etag: `"${saved}"` } };
    }),
];

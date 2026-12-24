// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, put, read, type Answer } from '../answer.ts';

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** The lifecycle states a version may have, by code, as the openEHR terminology names them. */
const STATES: Record<string, string> = {
    '532': 'complete',
    '553': 'incomplete',
    '800': 'inactive',
    '801': 'abandoned',
};

/** The invented compositions that are not complete, each by its object id with the state of its version 2. */
const UNFINISHED: Record<string, string> = {
    '5d0c7a2e-9f31-4e68-b2a7-c4d1e8f60a35': '553',
    '6e1d8b3f-0a42-4f79-83b8-d5e2f9a71b46': '800',
};

/** A version as its `ORIGINAL_VERSION` in the invented files, as far as the stub changes it. */
type Version = {
    lifecycle_state: { value: string; defining_code: { code_string: string } };
    data: { name: { value: string } };
};

/** Each saved version of a composition by its id, so a page that opens it again reads what was sent. */
const savedVersions = new Map<string, { data: Version['data']; state: string }>();

/** `version` in the lifecycle state `code`. */
function inState(version: Version, code: string): Version {
    const { lifecycle_state: state } = version;
    const defining_code = { ...state.defining_code, code_string: code };
    return { ...version, lifecycle_state: { ...state, value: STATES[code] ?? code, defining_code } };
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

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get('extensions/v1/access/caller', json(caller)),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ accept }) => {
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // A saved version is what was sent, version 1 the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) => {
        const uid = parts[0] ?? '';
        const name = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
        const saved = savedVersions.get(uid);
        if (saved) return json(inState({ ...read<Version>(name), data: saved.data }, saved.state));
        const state = UNFINISHED[uid.split('::')[0] ?? ''];
        return state === undefined ? fixture(name) : json(unfinished(state));
    }),
    get(
        /openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/revision_history/,
        fixture('revision-history.json'),
    ),
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition/, (asked) =>
        refused(JSON.parse(asked.body))
            ? json({ message: 'the template refuses the composition' }, 422)
            : { status: 201, headers: { etag: `W/"${CREATED}"` } },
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

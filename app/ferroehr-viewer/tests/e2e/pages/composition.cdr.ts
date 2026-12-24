// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, put, read, type Answer } from '../answer.ts';

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** Each saved version of a composition by its id, so a page that opens it again reads what was sent. */
const savedVersions = new Map<string, unknown>();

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

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ accept }) => {
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // A saved version is what was sent, version 1 the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) => {
        const uid = parts[0] ?? '';
        if (decodeURIComponent(uid) === ENTRIES) {
            const version = read<{ data: object }>('composition-version-1.json');
            return json({ ...version, data: { ...version.data, content: entries } });
        }
        const name = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
        const saved = savedVersions.get(uid);
        return saved === undefined ? fixture(name) : json({ ...read<object>(name), data: saved });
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
    put(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ body, ifMatch }) => {
        const document: unknown = JSON.parse(body);
        if (refused(document)) return json({ message: 'a newer version of the composition is saved' }, 412);
        const saved = nextVersion(ifMatch);
        savedVersions.set(saved, document);
        return { ...done, headers: { etag: `"${saved}"` } };
    }),
];

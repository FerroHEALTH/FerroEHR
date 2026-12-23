// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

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
        '{"vital_signs2/body_temperature/any_event:0/temperature|magnitude":37.2,"vital_signs2/body_temperature/any_event:0/temperature|units":"Cel","vital_signs2/composer|name":"Synthetic Clinician","vital_signs2/language|code":"en","vital_signs2/language|terminology":"ISO_639-1","vital_signs2/territory|code":"NL","vital_signs2/territory|terminology":"ISO_3166-1","vital_signs2/context/start_time":"2026-12-16T08:30:00Z","vital_signs2/context/setting|code":"232","vital_signs2/context/setting|value":"secondary medical care","vital_signs2/context/setting|terminology":"openehr"}',
    ],
    [
        'application/openehr.wt.structured+json',
        '{"vital_signs":{"pulse":[{"rate":[{"|magnitude":104,"|units":"/min"}]}]}}',
    ],
]);

/** The CKM vital signs operational template of the corpus, which every other ADL 1.4 template reads as. */
const VITAL_SIGNS = new URL('../../../../../corpus/templates/ckm/vital-signs.opt', import.meta.url);

/** The prescription template, whose elements take several kinds of value; any template named for one. */
const PRESCRIPTION = new URL('../../../../../corpus/templates/ckm/eprescription-fhir.opt', import.meta.url);

/** Whether `document`, in FLAT or canonical JSON, holds the refused magnitude. */
function refused(document: unknown): boolean {
    if (document === REFUSED_MAGNITUDE) return true;
    return typeof document === 'object' && document !== null && Object.values(document).some(refused);
}

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ accept }) => {
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // A saved version is what was sent, version 1 the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) => {
        const uid = parts[0] ?? '';
        const name = uid.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json';
        const saved = savedVersions.get(uid);
        return saved === undefined ? fixture(name) : json({ ...read<object>(name), data: saved });
    }),
    get(
        /openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/revision_history/,
        fixture('revision-history.json'),
    ),
    get(/openehr\/v1\/definition\/template\/adl1\.4\/(.+)/, ({ parts }) => ({
        type: 'application/xml',
        body: readFileSync(parts[0]?.includes('prescription') ? PRESCRIPTION : VITAL_SIGNS),
    })),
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

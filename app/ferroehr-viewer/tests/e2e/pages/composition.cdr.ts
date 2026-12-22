// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { done, fixture, get, json, post, put, type Answer, type Asked } from '../answer.ts';

/** The magnitude that makes the stub refuse a new composition as the template would, `422`, and a new version as stale, `412`. */
const REFUSED_MAGNITUDE = 999;

/** The version id the stub gives a new composition: the invented base version. */
const CREATED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1';

/** The version id the stub gives a saved version of a composition. */
const SAVED = '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::3';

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

/** The CKM vital signs operational template of the corpus, which every ADL 1.4 template reads as. */
const VITAL_SIGNS = new URL('../../../../../corpus/templates/ckm/vital-signs.opt', import.meta.url);

/** Whether the FLAT document `asked` carries holds the magnitude the stub refuses. */
function refused(asked: Asked): boolean {
    return Object.values(JSON.parse(asked.body) as Record<string, unknown>).includes(REFUSED_MAGNITUDE);
}

/** A composition, in the formats and versions its page reads, and the ones the form commits. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, ({ accept }) => {
        const document = documents.get(accept);
        return { status: document ? 200 : 406, type: accept, body: document ?? '' };
    }),
    // Version 1 is the invented base, any other the second.
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/version\/(.+)/, ({ parts }) =>
        fixture(parts[0]?.endsWith('::1') ? 'composition-version-1.json' : 'composition-version-2.json'),
    ),
    get(
        /openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_composition\/[0-9a-f-]+\/revision_history/,
        fixture('revision-history.json'),
    ),
    get(/openehr\/v1\/definition\/template\/adl1\.4\/.+/, () => ({
        type: 'application/xml',
        body: readFileSync(VITAL_SIGNS),
    })),
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition/, (asked) =>
        refused(asked)
            ? json({ message: 'the template refuses the composition' }, 422)
            : { status: 201, headers: { etag: `W/"${CREATED}"` } },
    ),
    put(/openehr\/v1\/ehr\/[0-9a-f-]+\/composition\/[^/]+/, (asked) =>
        refused(asked)
            ? json({ message: 'a newer version of the composition is saved' }, 412)
            : { ...done, headers: { etag: `"${SAVED}"` } },
    ),
];

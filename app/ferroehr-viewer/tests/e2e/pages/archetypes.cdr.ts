// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { fixture, get, post, type Answer } from '../answer.ts';

/** The CKM blood pressure archetype of the corpus, the source of every ADL 1.4 archetype. */
const BLOOD_PRESSURE = new URL(
    '../../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-OBSERVATION.blood_pressure.v2.adl',
    import.meta.url,
);

/** The archetypes of both releases, their ids alone and with their facts, one source, and an upload. */
export const answers: Answer[] = [
    get('openehr/v1/definition/archetype/adl1.4', fixture('archetypes-adl1.4.json')),
    get('openehr/v1/definition/archetype/adl2', fixture('archetypes-adl2.json')),
    get('openehr/v1/definition/archetype/adl1.4/summaries', fixture('archetype-summaries-adl1.4.json')),
    get('openehr/v1/definition/archetype/adl2/summaries', fixture('archetype-summaries-adl2.json')),
    get(/openehr\/v1\/definition\/archetype\/adl1\.4\/(?!summaries$)[^/]+/, () => ({
        type: 'text/plain',
        body: readFileSync(BLOOD_PRESSURE),
    })),
    get(/openehr\/v1\/definition\/archetype\/adl2\/(?!summaries$)[^/]+/, {
        ...fixture('archetype.adls'),
        type: 'text/plain',
    }),
    post('openehr/v1/definition/archetype/adl2', fixture('archetype-uploaded.json', 201)),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { fixture, get, json, post, problem, type Answer } from '../answer.ts';

/** The CKM blood pressure archetype of the corpus, the source of every ADL 1.4 archetype. */
const BLOOD_PRESSURE = new URL(
    '../../../../../corpus/archetypes/ckm/adl14/openEHR-EHR-OBSERVATION.blood_pressure.v2.adl',
    import.meta.url,
);

/** The id of the archetype the upload journey stores. */
const BED = 'openEHR-EHR-CLUSTER.example_bed.v0.1.0';

/** The archetypes of both releases, their ids, one source, and an upload. */
export const answers: Answer[] = [
    get('extensions/v1/definition/archetype/adl1.4', fixture('archetypes-adl1.4.json')),
    get('extensions/v1/definition/archetype/adl2', fixture('archetypes-adl2.json')),
    get(/extensions\/v1\/definition\/archetype\/adl1\.4\/[^/]+/, () => ({
        type: 'text/plain',
        body: readFileSync(BLOOD_PRESSURE),
    })),
    get(/extensions\/v1\/definition\/archetype\/adl2\/[^/]+/, {
        ...fixture('archetype.adls'),
        type: 'text/plain',
    }),
    post('extensions/v1/definition/archetype/adl2', ({ body }) =>
        body.includes('example_invalid')
            ? problem({
                  status: 422,
                  title: 'Unprocessable Content',
                  detail: 'the content fails validation at 1 path(s)',
                  errors: [{ path: '/definition', detail: 'VATID: the node id id9 is not defined in the terminology' }],
              })
            : json(BED, 201),
    ),
];

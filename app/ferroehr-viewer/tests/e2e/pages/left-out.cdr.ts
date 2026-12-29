// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, json, type Answer } from '../answer.ts';
import { TWIN_EHRS } from '../apart.ts';
import { BRANCHED, SENDER } from '../branched.ts';

/** `rows` for the one record that holds a composition with a branch, and none for any other. */
const branched = (ehrId: string | undefined, row: string[]) =>
    json({ columns: [], rows: ehrId === TWIN_EHRS[0] ? [row] : [] });

/** The versions on a branch, and the newest version of the composition that has one. */
export const answers: Answer[] = [
    aql(
        'of the versions on a branch',
        (q) => q.startsWith('SELECT v/uid/value FROM EHR e CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c'),
        ({ aql: asked }) => branched(asked?.parameters.ehr_id, [`${BRANCHED}::example.cdr::1.1.1`]),
    ),
    aql(
        'of the newest version of each composition with a branch',
        (q) => q.startsWith('SELECT v/uid/value, c/name/value FROM EHR e CONTAINS VERSIONED_OBJECT vo '),
        ({ aql: asked }) =>
            branched(asked?.parameters.ehr_id, [
                `${BRANCHED}::${SENDER}::2`,
                'Medication list at discharge from the department of internal medicine',
            ]),
    ),
];

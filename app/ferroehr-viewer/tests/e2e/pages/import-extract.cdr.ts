// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, type Answer } from '../answer.ts';

/**
 * The import of `extract.json`: the CDR does not hold its EHR, and its answer to the import says
 * that one composition did not pass its template. The template lists are the overview's.
 */
export const answers: Answer[] = [
    get('openehr/v1/ehr/3e8b1f60-7c24-4d95-a1b3-6f0d2c5e9a47', json({ message: 'the CDR holds no such EHR' }, 404)),
    post('extensions/v1/message/import', {
        ...fixture('extract-imported.json', 201),
        headers: { 'ferroehr-notices': 'template-refused=1' },
    }),
];

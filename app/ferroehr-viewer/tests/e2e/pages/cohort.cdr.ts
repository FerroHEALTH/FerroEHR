// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, get, json, post, type Answer } from '../answer.ts';

/** The cohort count after each criterion, and the count the CDR's cohort extension releases. */
export const answers: Answer[] = [
    aql(
        'of a cohort count',
        (q) => q.startsWith('SELECT COUNT(DISTINCT e/ehr_id/value) AS n FROM EHR e'),
        // The problem alone, then with a result over it.
        (asked) => {
            const q = asked.aql?.q ?? '';
            const n = q.includes('laboratory_test_analyte') ? 38 : 412;
            return json({ q, columns: [{ name: 'n', path: 'n' }], rows: [[n]] });
        },
    ),
    /** The concept as the terminology server names it. */
    get('extensions/v1/terminology/http:%2F%2Fsnomed.info%2Fsct/term/233604007', () =>
        json({ terms: { '233604007': { code: '233604007', text: 'Pneumonia' } } }),
    ),
    post('extensions/v1/query/cohort', ({ body }) =>
        json({
            meta: { cohort: { size: 4, served_ehrs: 0, suppressed: false, definition: 'e2e' } },
            q: (JSON.parse(body) as { q: string }).q,
            columns: [{ name: 'n', path: 'n' }],
            rows: [[4]],
        }),
    ),
];

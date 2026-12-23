// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, json, post, type Answer } from '../answer.ts';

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
    post('extensions/v1/query/cohort', ({ body }) =>
        json({
            meta: { cohort: { size: 4, served_ehrs: 0, suppressed: false, definition: 'e2e' } },
            q: (JSON.parse(body) as { q: string }).q,
            columns: [{ name: 'n', path: 'n' }],
            rows: [[4]],
        }),
    ),
];

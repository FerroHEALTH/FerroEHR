// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, json, type Answer } from '../answer.ts';

/** The run of the query the AQL editor's screen writes. */
export const answers: Answer[] = [
    aql('the AQL editor writes', (q) => q.startsWith('SELECT e/ehr_id/value AS ehr'), fixture('aql-run.json')),
    // A weight measured once among three pulses.
    aql(
        'of two series',
        (q) => q.startsWith('SELECT c/context/start_time/value AS time, p/data'),
        json({
            q: '',
            columns: ['time', 'pulse', 'weight'].map((name) => ({ name, path: name })),
            rows: [
                ['2026-12-18T10:42:00Z', 72, null],
                ['2026-12-17T10:42:00Z', 75, 71.5],
                ['2026-12-16T10:42:00Z', 80, null],
            ],
        }),
    ),
    // Thirty rows, each naming the query it is of, from the row `offset` on.
    aql(
        'of more than one page',
        (q) => q.startsWith('SELECT c/name/value AS name, c/name/value AS name'),
        (asked) => {
            const { offset = 0, fetch = 30 } = JSON.parse(asked.body) as { offset?: number; fetch?: number };
            const of = asked.aql?.q.includes('$name') ? 'second query' : 'first query';
            const rows = Array.from({ length: 30 }, (_, row) => [
                `${of} ${String(row + 1)}`,
                row === 0 ? null : row === 1 ? '-' : `other ${String(row + 1)}`,
            ]);
            return json({
                q: asked.aql?.q,
                columns: [
                    { name: 'name', path: 'c/name/value' },
                    { name: 'name', path: 'c/name/value' },
                ],
                rows: rows.slice(offset, offset + fetch),
            });
        },
    ),
];

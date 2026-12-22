// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, type Answer } from '../answer.ts';

/** A made-up count of the commits of the day `from` starts, lower at the weekend. */
function committedOn(from: string): number {
    const day = new Date(from);
    const weekend = day.getUTCDay() === 0 || day.getUTCDay() === 6;
    return 2100 + ((day.getUTCDate() * 37) % 600) - (weekend ? 900 : 0);
}

/** The overview: the CDR's status, its templates, and the counts of what it holds. */
export const answers: Answer[] = [
    get('status', fixture('status.json')),
    // The full status document, on the management surface of the CDR's origin.
    get('/management/status', fixture('full-status.json')),
    get('openehr/v1/definition/template/adl1.4', fixture('templates-adl1.4.json')),
    get('openehr/v1/definition/template/adl2', fixture('templates-adl2.json')),
    aql('of the count of the EHRs', (q) => q === 'SELECT COUNT(e/ehr_id/value) FROM EHR e', fixture('count-ehrs.json')),
    aql(
        'of the count of the new EHRs',
        (q) => q.startsWith('SELECT COUNT(e/ehr_id/value)') && q.includes('time_created'),
        fixture('count-ehrs-since.json'),
    ),
    aql(
        'of the count of the compositions',
        (q) => q === 'SELECT COUNT(c/uid/value) FROM EHR e CONTAINS COMPOSITION c',
        fixture('count-compositions.json'),
    ),
    aql(
        'of the commits of a day',
        (q) => q.startsWith('SELECT COUNT(v/uid/value)'),
        ({ aql: query }) => {
            const from = query?.parameters.from;
            return from
                ? json({ columns: [{ name: 'count' }], rows: [[committedOn(from)]] })
                : fixture('count-committed.json');
        },
    ),
];

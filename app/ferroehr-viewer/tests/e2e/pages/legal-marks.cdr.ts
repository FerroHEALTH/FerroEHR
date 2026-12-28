// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, post, read, type Answer } from '../answer.ts';
import { isArchived } from '../archived.ts';
import { records } from './patients.cdr.ts';
import { REFUSED_EHR, RESTRICTED_EHR } from './status.cdr.ts';

/** A record whose list of compositions the invented CDR refuses. */
export const UNLISTED_EHR = '0f1e2d3c-4b5a-4968-8776-655443322110';

/** The invented records the CDR holds and names nobody of. */
const UNNAMED = new Set([REFUSED_EHR, RESTRICTED_EHR, UNLISTED_EHR]);

/** Whether the invented CDR holds the record `ehr`. */
const held = (ehr: string) => UNNAMED.has(ehr) || isArchived(ehr) || records().rows.some(([one]) => one === ehr);

/** A hold of the access-delay register, as far as the stub dates one. */
type Delay = { id: string; vo_id: string; withheld_until: string };

/** The holds of a record: one that ends in two days, and one of a composition the lists do not name, which ended. */
function delays() {
    const { access_delays: held } = read<{ access_delays: Delay[] }>('marks-delays.json');
    const inTwoDays = new Date(Date.now() + 2 * 86_400_000).toISOString();
    return {
        access_delays: held.flatMap((hold) => [
            { ...hold, withheld_until: inTwoDays },
            { ...hold, id: '5a7c9e1b-3d5f-4a7c-9e1b-3d5f7a9c0002', vo_id: '9c0d1e2f-7a8b-4c9d-8e1f-2a3b4c5d6e7f' },
        ]),
    };
}

/** A record's legal marks: the registers it reads, the marks it writes and the compositions to hold. */
export const answers: Answer[] = [
    // The CDR answers the register of every record it holds, one it names nobody of among them.
    get('extensions/v1/admin/restriction', ({ search }) =>
        held(search.get('ehr_id') ?? '')
            ? fixture('marks-restrictions.json')
            : json({ message: 'the stub CDR holds no such EHR' }, 404),
    ),
    get('extensions/v1/admin/research-objection', fixture('marks-objection.json')),
    get('extensions/v1/admin/access-delay', () => json(delays())),
    get('extensions/v1/admin/retention/anchor', fixture('marks-anchor.json')),
    get('extensions/v1/admin/retention/hold', fixture('marks-holds.json')),
    post('extensions/v1/admin/restriction', done),
    post('extensions/v1/admin/restriction/lift', done),
    post('extensions/v1/admin/research-objection', done),
    post('extensions/v1/admin/access-delay', done),
    post('extensions/v1/admin/access-delay/release', done),
    aql(
        'of the compositions a hold can name',
        (q) =>
            q.startsWith('SELECT c/uid/value, c/name/value, c/context/start_time/value FROM') &&
            q.endsWith(' LIMIT 200'),
        ({ aql: asked }) => {
            if (asked?.parameters.ehr_id === UNLISTED_EHR) return json({ message: 'refused for the journey' }, 403);
            return isArchived(asked?.parameters.ehr_id)
                ? json({ q: '', rows: [] })
                : fixture('marks-compositions.json');
        },
    ),
];

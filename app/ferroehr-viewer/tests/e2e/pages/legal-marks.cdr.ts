// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, post, put, read, type Answer } from '../answer.ts';

/** The retention facts of one EHR, as the CDR's register holds and takes them. */
type Anchor = {
    jurisdiction: string;
    anchored_at: string | null;
    hold_at: string | null;
    hold_ground: string | null;
};

/** The facts a journey recorded, by their EHR, and one EHR that has none; any other holds the fixture's. */
const anchors = new Map<string, Anchor | null>([['5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368', null]]);

/** A record's legal marks: the registers it reads, the marks it writes and the compositions to hold. */
export const answers: Answer[] = [
    get('extensions/v1/admin/restriction', fixture('marks-restrictions.json')),
    get('extensions/v1/admin/research-objection', fixture('marks-objection.json')),
    get('extensions/v1/admin/access-delay', fixture('marks-delays.json')),
    get('extensions/v1/admin/retention/anchor', ({ search }) => {
        const anchor = anchors.get(search.get('ehr_id') ?? '');
        return json(anchor === undefined ? read('marks-anchor.json') : { anchor });
    }),
    // The register takes the facts whole: a part left out is cleared, and a hold needs its ground.
    put('extensions/v1/admin/retention/anchor', ({ body }) => {
        const { ehr_id, ...facts } = JSON.parse(body) as Partial<Anchor> & { ehr_id: string };
        if (!facts.jurisdiction || (facts.hold_at && !facts.hold_ground)) {
            return json({ message: 'the retention register refused the anchor' }, 400);
        }
        const { jurisdiction, anchored_at = null, hold_at = null, hold_ground = null } = facts;
        anchors.set(ehr_id, { jurisdiction, anchored_at, hold_at, hold_ground });
        return done;
    }),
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
        fixture('marks-compositions.json'),
    ),
];

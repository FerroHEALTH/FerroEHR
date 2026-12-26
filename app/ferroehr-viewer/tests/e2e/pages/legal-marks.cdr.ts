// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, post, type Answer } from '../answer.ts';
import { isArchived } from '../archived.ts';
import { RESTRICTED_EHR } from './status.cdr.ts';

/** The invented records the CDR holds and names nobody of. */
const UNNAMED = new Set([RESTRICTED_EHR, '0f1e2d3c-4b5a-4968-8776-655443322110']);

/** A record's legal marks: the registers it reads, the marks it writes and the compositions to hold. */
export const answers: Answer[] = [
    get('extensions/v1/admin/restriction', fixture('marks-restrictions.json')),
    // The CDR tells an administrator that it holds a record it names nobody of.
    get('extensions/v1/admin/ehr-access', ({ search }) => {
        const ehr = search.get('ehr_id') ?? '';
        return UNNAMED.has(ehr)
            ? json({ ehr_id: ehr, versions: [] })
            : json({ message: 'the stub CDR holds no such EHR' }, 404);
    }),
    get('extensions/v1/admin/research-objection', fixture('marks-objection.json')),
    get('extensions/v1/admin/access-delay', fixture('marks-delays.json')),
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
        ({ aql: asked }) =>
            isArchived(asked?.parameters.ehr_id) ? json({ q: '', rows: [] }) : fixture('marks-compositions.json'),
    ),
];

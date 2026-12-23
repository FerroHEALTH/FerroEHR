// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, put, type Answer } from '../answer.ts';

/** An EHR's access settings, below the root. */
const EHR_ACCESS = /extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access/;

/** A record's access settings, their versions and a next version. */
export const answers: Answer[] = [
    get(EHR_ACCESS, fixture('ehr-access.json')),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/revision_history/, fixture('ehr-access-history.json')),
    put(EHR_ACCESS, done),
    aql(
        "of the count of a record's documents of one kind",
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && q.includes('$ehr_id') && / = \$template\b/.test(q),
        json({ columns: [{ name: 'count' }], rows: [[3]] }),
    ),
];

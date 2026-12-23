// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, put, type Answer } from '../answer.ts';

/** The directory of an EHR, below the root. */
const DIRECTORY = /openehr\/v1\/ehr\/[0-9a-f-]+\/directory/;

/** A record's directory, its versions, the compositions it can refer to and a next version. */
export const answers: Answer[] = [
    get(DIRECTORY, fixture('directory.json')),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/directory\/[^/]+/, fixture('directory.json')),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_directory\/revision_history/, fixture('directory-history.json')),
    put(DIRECTORY, done),
    aql(
        'of the compositions a folder can refer to',
        (q) => q.startsWith('SELECT v/uid/value, c/name/value, c/archetype_details'),
        fixture('directory-compositions.json'),
    ),
];

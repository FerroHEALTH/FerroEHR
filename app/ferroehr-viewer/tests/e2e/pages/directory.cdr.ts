// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, put, type Answer } from '../answer.ts';
import { isArchived } from '../archived.ts';

/** The directory of an EHR, below the root. */
const DIRECTORY = /openehr\/v1\/ehr\/[0-9a-f-]+\/directory/;

/** A record's directory, its versions, the compositions it can refer to and a next version. */
export const answers: Answer[] = [
    get(DIRECTORY, fixture('directory.json')),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/directory\/[^/]+/, fixture('directory.json')),
    put(DIRECTORY, done),
    aql(
        'of the versioned object of the directory',
        (q) => q.startsWith('SELECT v/uid/value FROM') && q.includes('CONTAINS FOLDER f'),
        json({ q: '', rows: [['d9b2c3f4-1a5e-4b7c-8f60-3c4d5e6f7a80::example.cdr::3']] }),
    ),
    aql(
        'of the versions of the directory',
        (q) => q.startsWith('SELECT v/uid/value, v/commit_audit/system_id'),
        fixture('directory-versions.json'),
    ),
    aql(
        'of the state of the directory',
        (q) => q.includes('v/lifecycle_state') && q.includes('CONTAINS FOLDER f'),
        json({ q: '', rows: [['d9b2c3f4-1a5e-4b7c-8f60-3c4d5e6f7a80::example.cdr::3', '532']] }),
    ),
    aql(
        'of the compositions a folder can refer to',
        (q) => q.startsWith('SELECT v/uid/value, v/lifecycle_state/defining_code/code_string, c/name/value, c/arch'),
        ({ aql: asked }) =>
            isArchived(asked?.parameters.ehr_id) ? json({ q: '', rows: [] }) : fixture('directory-compositions.json'),
    ),
];

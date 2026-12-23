// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, put, remove, type Answer } from '../answer.ts';

/** The item tags of a composition or the status, below the root. */
const TARGET_TAGS = /openehr\/v1\/ehr\/[0-9a-f-]+\/(?:composition|ehr_status)\/[^/]+\/tags/;

/** A record's item tags, the compositions a tag can be set on, and the tags it sets and removes. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/tags/, fixture('tags.json')),
    get(TARGET_TAGS, fixture('target-tags.json')),
    put(TARGET_TAGS, done),
    remove(/openehr\/v1\/ehr\/[0-9a-f-]+\/(?:composition|ehr_status)\/[^/]+\/tags\/[^/]+/, done),
    aql(
        'of the compositions a tag can name',
        (q) =>
            q.startsWith('SELECT c/uid/value, c/name/value, c/context/start_time/value FROM') && !q.includes(' LIMIT '),
        fixture('tag-compositions.json'),
    ),
];

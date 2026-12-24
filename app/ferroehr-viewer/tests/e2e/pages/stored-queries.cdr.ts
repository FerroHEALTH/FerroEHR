// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, put, read, remove, type Answer } from '../answer.ts';

/** A stored query's versions, below the root (ITS-REST 1.1.0 Definition API). */
const STORED_QUERY = /openehr\/v1\/definition\/query\/(.+)/;

/** The stored queries, one with its versions, its run, a saved version and a deleted one. */
export const answers: Answer[] = [
    get('openehr/v1/definition/query', fixture('stored-queries.json')),
    get(STORED_QUERY, ({ parts }) => {
        const name = (parts[0] ?? '').toLowerCase();
        return json(
            read<{ name: string }[]>('stored-query.json').filter((query) => query.name.toLowerCase().startsWith(name)),
        );
    }),
    put(STORED_QUERY, { status: 200 }),
    // `aql` is the ad hoc run, which the page that writes the query answers.
    post(/openehr\/v1\/query\/(?!aql$)[^/]+/, fixture('stored-query-run.json')),
    post(/openehr\/v1\/query\/[^/]+\/[^/]+/, fixture('stored-query-run.json')),
    remove(/extensions\/v1\/admin\/query\/[^/]+\/[^/]+/, done),
];

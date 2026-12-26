// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, read, type Answer } from '../answer.ts';

/** The care relationships of a subject, below the root. */
const CARE = 'extensions/v1/care_relationship';

/** A record's care relationships, the live ones or `all`, and a new one. */
export const answers: Answer[] = [
    get(CARE, ({ search }) => {
        const relationships = read<{ time_validity: { upper_unbounded: boolean } }[]>('care-relationships.json');
        const all = search.get('all') === 'true';
        return json(relationships.filter((one) => all || one.time_validity.upper_unbounded));
    }),
    post(CARE, fixture('care-relationships.json', 201)),
];

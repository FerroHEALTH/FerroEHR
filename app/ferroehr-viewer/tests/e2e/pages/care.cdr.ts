// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, read, type Answer } from '../answer.ts';

/** The care relationships of a subject, below the root. */
const CARE = 'extensions/v1/care_relationship';

/** The value set of the care roles, below the root. */
const CARE_ROLES =
    'extensions/v1/terminology/HL7_ParticipationType/value_set/http:%2F%2Fterminology.hl7.org%2FValueSet%2Fv3-ParticipationType';

/** A record's care relationships, the live ones or `all`, the roles they take and a new one. */
export const answers: Answer[] = [
    get(CARE, ({ search }) => {
        const relationships = read<{ time_validity: { upper_unbounded: boolean } }[]>('care-relationships.json');
        const all = search.get('all') === 'true';
        return json(relationships.filter((one) => all || one.time_validity.upper_unbounded));
    }),
    get(CARE_ROLES, fixture('care-roles.json')),
    post(CARE, fixture('care-relationships.json', 201)),
];

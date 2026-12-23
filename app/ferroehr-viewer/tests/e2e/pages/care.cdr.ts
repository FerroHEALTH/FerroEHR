// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, read, type Answer } from '../answer.ts';

/** The care relationships of a subject, below the root. */
const CARE = 'extensions/v1/care_relationship';

/** The value set of the care roles, below the root. */
const CARE_ROLES =
    'extensions/v1/terminology/HL7_ParticipationType/value_set/http:%2F%2Fterminology.hl7.org%2FValueSet%2Fv3-ParticipationType';

/** One invented relationship, as much of it as the stub reads. */
type Related = { source: { id: { value: string } }; target: { id: { value: string } } };

/** A page of the invented relationships that reach the party `carer`: those that name it or a team it is a member of. */
function reaching(carer: string, search: URLSearchParams) {
    const { relationships, memberships } = read<{ relationships: Related[]; memberships: Related[] }>(
        'party-care.json',
    );
    const teams = memberships.filter((one) => one.source.id.value === carer).map((one) => one.target.id.value);
    const offset = Number(search.get('offset') ?? 0);
    return relationships
        .filter((one) => [carer, ...teams].includes(one.target.id.value))
        .slice(offset, offset + Number(search.get('fetch') ?? 100));
}

/** The care relationships of a record or of a carer, the live ones or `all`, the roles they take and a new one. */
export const answers: Answer[] = [
    get(CARE, ({ search }) => {
        const carer = search.get('carer');
        if (carer !== null) return json(reaching(carer, search));
        const relationships = read<{ time_validity: { upper_unbounded: boolean } }[]>('care-relationships.json');
        const all = search.get('all') === 'true';
        return json(relationships.filter((one) => all || one.time_validity.upper_unbounded));
    }),
    get(CARE_ROLES, fixture('care-roles.json')),
    post(CARE, fixture('care-relationships.json', 201)),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, put, read, type Answer } from '../answer.ts';

/** The one an identity provider keeps; every other id answers the membership of the invented ward. */
const PROVISIONED = '6f00ff00-0000-4000-8000-000000000009';

/** One membership with its versions, its next version and a new one; the Party page's file answers the list it is found in. */
export const answers: Answer[] = [
    get(/extensions\/v1\/demographic\/party_relationship\/([0-9a-f-]+)/, ({ parts }) =>
        fixture(parts[0] === PROVISIONED ? 'membership-provisioned.json' : 'membership.json'),
    ),
    get(
        /extensions\/v1\/demographic\/versioned_party_relationship\/6f00ff00-[0-9a-f-]+\/revision_history/,
        fixture('membership-history.json'),
    ),
    get(/extensions\/v1\/demographic\/versioned_party_relationship\/6f00ff00-[0-9a-f-]+\/version\/.+/, () =>
        json({ ...read<object>('party-version.json'), data: read<object>('membership.json') }),
    ),
    put(/extensions\/v1\/demographic\/party_relationship\/[0-9a-f-]+/, done),
    post('extensions/v1/demographic/party_relationship', ({ body }) =>
        body.includes('"member_of"')
            ? { status: 201 }
            : json({ message: 'the stub CDR counts no such membership' }, 422),
    ),
];

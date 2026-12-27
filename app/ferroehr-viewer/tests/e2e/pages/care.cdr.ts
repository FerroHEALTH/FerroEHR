// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, json, post, read, type Answer } from '../answer.ts';

/** A record's care relationships, ended ones too, each complete; and each version of one the pages write. */
export const answers: Answer[] = [
    aql(
        'of the care relationships of a person',
        (q) => q.includes('CONTAINS PARTY_RELATIONSHIP r') && q.includes('$person'),
        () => json({ columns: [], rows: read<object[]>('care-relationships.json').map((one) => [one, '532']) }),
    ),
    post('openehr/v1/demographic/contribution', ({ body }) =>
        body.includes('"under_care_of"') || body.includes('"523"')
            ? { status: 201 }
            : json({ message: 'the stub CDR takes care relationships alone' }, 422),
    ),
];

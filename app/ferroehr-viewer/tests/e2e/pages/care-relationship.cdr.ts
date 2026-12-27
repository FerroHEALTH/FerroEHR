// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, read, type Answer } from '../answer.ts';

/** The versions of one care relationship; the memberships, whose ids open with `6f00ff00-`, are their own page's. The Care tab's file answers the list it is found in and every write. */
export const answers: Answer[] = [
    get(
        /extensions\/v1\/demographic\/versioned_party_relationship\/(?!6f00ff00-)[0-9a-f-]+\/revision_history/,
        fixture('care-relationship-history.json'),
    ),
    get(/extensions\/v1\/demographic\/versioned_party_relationship\/(?!6f00ff00-)[0-9a-f-]+\/version\/.+/, () =>
        json({ ...read<object>('party-version.json'), data: read<object[]>('care-relationships.json')[0] }),
    ),
];

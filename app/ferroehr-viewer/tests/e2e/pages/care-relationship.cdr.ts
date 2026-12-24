// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, put, read, remove, type Answer } from '../answer.ts';

/** The versions of one care relationship, its next version and its removal; the Care tab's file answers the list it is found in. */
export const answers: Answer[] = [
    get(
        /extensions\/v1\/versioned_care_relationship\/[0-9a-f-]+\/revision_history/,
        fixture('care-relationship-history.json'),
    ),
    get(/extensions\/v1\/versioned_care_relationship\/[0-9a-f-]+\/version\/.+/, () =>
        json({ ...read<object>('party-version.json'), data: read<object[]>('care-relationships.json')[0] }),
    ),
    put(/extensions\/v1\/care_relationship\/[0-9a-f-]+/, done),
    remove(/extensions\/v1\/care_relationship\/[0-9a-f-]+/, done),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, put, type Answer } from '../answer.ts';

/** The access policy itself: its versions, and the commit of a new one, which the CDR answers with it. */
export const answers: Answer[] = [
    get('extensions/v1/admin/access_policy/history', fixture('access-policy-history.json')),
    put('extensions/v1/admin/access_policy', ({ body }) => ({ body })),
];

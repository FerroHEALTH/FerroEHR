// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, put, type Answer } from '../answer.ts';

/** What the retention page reads and writes: the register and the EHRs due for disposal. */
export const answers: Answer[] = [
    get('extensions/v1/admin/retention/policy', fixture('retention-policy.json')),
    get('extensions/v1/admin/retention/due', fixture('retention-due.json')),
    put('extensions/v1/admin/retention/policy', done),
];

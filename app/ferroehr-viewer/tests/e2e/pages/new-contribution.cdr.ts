// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { json, post, type Answer } from '../answer.ts';

/** The magnitude that makes the stub refuse a contribution, as one of its new versions is stale. */
const STALE = /"magnitude":999\b/;

/** The commit of several changes of an EHR as one contribution. */
export const answers: Answer[] = [
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/contribution/, ({ body }) =>
        STALE.test(body) ? json({ message: 'a newer version of the composition is saved' }, 412) : { status: 201 },
    ),
];

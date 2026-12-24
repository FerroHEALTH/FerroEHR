// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, post, type Answer } from '../answer.ts';

/** An EHR's return from the archival tier, and a party's moves to and from it. */
export const answers: Answer[] = [
    post('extensions/v1/admin/archive/ehrs/restore', done),
    post('extensions/v1/admin/archive/parties', done),
    post('extensions/v1/admin/archive/parties/restore', done),
];

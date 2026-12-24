// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, post, type Answer } from '../answer.ts';

/** The moves of an EHR and of a party to and from the archival tier. */
export const answers: Answer[] = [
    post('extensions/v1/admin/archive/ehrs', done),
    post('extensions/v1/admin/archive/ehrs/restore', done),
    post('extensions/v1/admin/archive/parties', done),
    post('extensions/v1/admin/archive/parties/restore', done),
];

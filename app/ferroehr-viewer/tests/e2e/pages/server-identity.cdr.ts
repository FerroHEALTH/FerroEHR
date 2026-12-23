// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, type Answer } from '../answer.ts';

/** The identity messages the CDR refused, and the retry and the settlement of one. */
export const answers: Answer[] = [
    get('extensions/v1/admin/pmir/messages', fixture('pmir-messages.json')),
    post(/extensions\/v1\/admin\/pmir\/messages\/[0-9a-f-]+\/retry/, json({ state: 'received' }, 202)),
    post(/extensions\/v1\/admin\/pmir\/messages\/[0-9a-f-]+\/settle/, json({ decision: 'discard', lifted: 0 })),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, type Answer } from '../answer.ts';

/** The delivery of the audit records, and the retry of every parked one. */
export const answers: Answer[] = [
    get('extensions/v1/admin/audit-delivery', fixture('audit-delivery.json')),
    post('extensions/v1/admin/audit-delivery/retry', ({ body }) =>
        body === '{"all":true}' ? json({ retried: 1 }) : json({ message: 'the page asks for every record' }, 400),
    ),
];

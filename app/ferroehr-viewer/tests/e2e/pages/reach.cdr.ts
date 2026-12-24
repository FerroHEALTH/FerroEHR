// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, type Answer } from '../answer.ts';

/** What the user of the provider reaches: everything, as an administrator does. */
export const answers: Answer[] = [
    get(
        'extensions/v1/access/reach',
        json({
            records: true,
            administrator: true,
            access_log: true,
            parties: true,
            definitions: true,
            barred_templates: [],
        }),
    ),
];

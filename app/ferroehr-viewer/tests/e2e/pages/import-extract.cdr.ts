// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, post, type Answer } from '../answer.ts';

/**
 * The check of an EHR Extract and its import. A file naming the invented template
 * `Invented.Absent.v1` is answered with a missing template and an invalid composition.
 */
export const answers: Answer[] = [
    post('extensions/v1/message/import-check', ({ body }) =>
        fixture(body.includes('Invented.Absent.v1') ? 'extract-check-missing.json' : 'extract-checked.json'),
    ),
    post('extensions/v1/message/import', fixture('extract-imported.json', 201)),
];

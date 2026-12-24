// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, json, post, type Answer } from '../answer.ts';

/**
 * The check of an EHR Extract and its import. A file naming the invented template
 * `Invented.Absent.v1` is answered with a missing template and an invalid composition,
 * and one naming `NO_EXTRACT` is refused before anything in it is looked at.
 */
export const answers: Answer[] = [
    post('extensions/v1/message/import-check', ({ body }) =>
        body.includes('NO_EXTRACT')
            ? json({ ehr_id: null, refusal: { status: 400, message: 'an invented refusal' }, compositions: [] })
            : fixture(body.includes('Invented.Absent.v1') ? 'extract-check-missing.json' : 'extract-checked.json'),
    ),
    post('extensions/v1/message/import', fixture('extract-imported.json', 201)),
];

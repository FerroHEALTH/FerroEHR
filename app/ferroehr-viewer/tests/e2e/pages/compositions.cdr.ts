// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, type Answer } from '../answer.ts';

/** A record's composition list, its count, and the templates and composers it narrows by. */
export const answers: Answer[] = [
    aql(
        'of the compositions of a record',
        (q) => q.startsWith('SELECT c/uid/value, c/name/value, c/archetype_details/template_id/value, c/composer/name'),
        fixture('record-compositions.json'),
    ),
    aql(
        'of the count of a record',
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && q.includes('$ehr_id'),
        fixture('count-record-compositions.json'),
    ),
    aql(
        'of the templates of a record',
        (q) => q.startsWith('SELECT DISTINCT c/archetype_details'),
        fixture('record-templates.json'),
    ),
    aql(
        'of the composers of a record',
        (q) => q.startsWith('SELECT DISTINCT c/composer'),
        fixture('record-composers.json'),
    ),
];

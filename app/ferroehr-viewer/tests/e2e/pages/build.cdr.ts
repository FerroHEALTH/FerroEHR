// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, type Answer } from '../answer.ts';

/** The run of a built query, which spans every EHR and opens on a line of its own. */
export const answers: Answer[] = [
    aql(
        'the query builder writes',
        (q) => q.startsWith('SELECT\n') && q.includes('c/archetype_details/template_id/value = $template'),
        fixture('stored-query-run.json'),
    ),
];

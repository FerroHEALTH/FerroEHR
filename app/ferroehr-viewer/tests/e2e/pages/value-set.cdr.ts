// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, read, type Answer } from '../answer.ts';

/** The composition categories of the openEHR terminology, and whether they hold a code. */
export const answers: Answer[] = [
    get('extensions/v1/terminology/openehr/value_set/composition_category', fixture('value-set.json')),
    get('extensions/v1/terminology/openehr/value_set/composition_category/validate', ({ search }) => {
        const { terms } = read<{ terms: Record<string, unknown> }>('value-set.json');
        return json({ valid: (search.get('candidate_code') ?? '') in terms });
    }),
];

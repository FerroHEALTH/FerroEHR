// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { json, post, problem, type Answer } from '../answer.ts';

/** The magnitude that makes the stub refuse a contribution, as one of its new versions is stale. */
const STALE = /"magnitude":999\b/;

/** The magnitude that makes the stub refuse the second version of a contribution, as its template does not allow it. */
const REFUSED = /"magnitude":998\b/;

/** The CDR's refusal of the second version of a contribution, by the paths of the refused nodes. */
const notAllowed = problem({
    type: 'https://ferroehr.eu/docs/latest/using-the-api/problems.html#validation-failed',
    title: 'The content fails validation',
    status: 422,
    detail: 'the content fails validation at 2 path(s)',
    errors: [
        { path: 'versions[1]//content[0]/data/events[0]/data/items[0]/value/magnitude', detail: 'out of range' },
        { path: 'versions[1]//content[2]/data/events[0]/data/items[0]/value/units', detail: 'not a listed unit' },
    ],
});

/** The commit of several changes of an EHR as one contribution. */
export const answers: Answer[] = [
    post(/openehr\/v1\/ehr\/[0-9a-f-]+\/contribution/, ({ body }) => {
        if (REFUSED.test(body)) return notAllowed;
        return STALE.test(body)
            ? json({ message: 'a newer version of the composition is saved' }, 412)
            : { status: 201 };
    }),
];

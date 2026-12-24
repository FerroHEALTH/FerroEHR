// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, json, post, type Answer } from '../answer.ts';

/** The sweep over the stored versions; the one EHR a test names holds none. */
export const answers: Answer[] = [
    post('extensions/v1/admin/integrity/verify', ({ search }) =>
        search.has('ehr_id')
            ? json({
                  versions_checked: 0,
                  versions_with_body: 0,
                  versions_without_body: 0,
                  mismatch_count: 0,
                  mismatches: [],
                  truncated: false,
                  elapsed_ms: 2,
              })
            : fixture('integrity-verify.json'),
    ),
];

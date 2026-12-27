// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// Two invented accounts who are no administrator: `synthetic-clinician` reads records, and
// `synthetic-visitor` reads none, as a patient whose token carries no scope of the viewer. The CDR
// refuses them by their role alone. No specification governs the stub: our own test design.

import { json, problem, type Asked, type Reply } from './answer.ts';

/** The routes the CDR answers to an administrator alone, beside the queries over an access log. */
const ADMINISTRATORS = /^extensions\/v1\/(admin\/|fhir\/)/;

/** What the role of `who` answers whatever it asks, or null for what the invented CDR answers. */
export function roleReply(who: string | null, one: Asked): Reply | null {
    const records = who === 'synthetic-clinician';
    if (!records && who !== 'synthetic-visitor') return null;
    if (one.below === 'extensions/v1/access/reach') {
        return json({
            records,
            administrator: false,
            access_log: false,
            parties: false,
            definitions: false,
            barred_templates: ['Example medication list.v1'],
        });
    }
    // The sign-in check and the public status answer every account.
    if (one.below === 'status' || one.below === 'openehr/v1/definition/template/adl1.4') return null;
    const log = one.aql?.q.includes('FROM ACCESS_LOG_ENTRY');
    if (records && !log && !ADMINISTRATORS.test(one.below)) return null;
    return problem({ status: 403, title: 'Forbidden', detail: 'the caller may not read this' });
}

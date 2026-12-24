// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, problem, put, read, type Answer, type Asked, type Reply } from '../answer.ts';

/** An EHR's status, below the root. */
const EHR_STATUS = /openehr\/v1\/ehr\/([0-9a-f-]+)\/ehr_status/;

/** An invented record the stub refuses the user, as a CDR does without a care relationship. */
const REFUSED_EHR = 'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';

/** An invented record whose processing is restricted (GDPR Art. 18), which the stub refuses at every read. */
const RESTRICTED_EHR = '5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368';

/** An invented record whose status names a subject this CDR holds no person for, in no patient list. */
const NAMELESS_EHR = '3e7a9c52-6d18-4b0f-a2c4-9f5b1e8d7063';

/** The CDR's refusal of a user with no care relationship. */
const noCareRelationship = problem({
    title: 'Forbidden',
    status: 403,
    detail: 'refused-no-care-relationship',
    refusal: 'refused-no-care-relationship',
});

/** The CDR's refusal of a record under a restriction of processing. */
const restricted = problem({
    type: 'https://example.org/problems/processing-restricted',
    title: 'Processing of this record is restricted',
    status: 403,
});

/** The refusal of the status of the EHR `asked` names first, null for a user who may read it. */
function refusal({ parts, purpose, reason }: Asked): Reply | null {
    if (parts[0] === RESTRICTED_EHR) return restricted;
    // The access policy of the invented CDR admits a treatment with a reason, and no emergency.
    const admitted = purpose === 'TREAT' && reason !== '';
    return parts[0] === REFUSED_EHR && !admitted ? noCareRelationship : null;
}

/** Whom the EHR `id` is about, as the CDR answers it: no count and no commit time. */
function subject(id: string | undefined): Reply {
    const flags = { ehr_id: id, is_queryable: true, is_modifiable: true };
    if (id === NAMELESS_EHR) return json({ ...flags, subject_id: '****7063', subject_namespace: 'example.pseudonym' });
    const { patients } = read<{ patients: Record<string, unknown>[] }>('patients.json');
    const found = patients.find((one) => one.ehr_id === id);
    if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
    const { compositions: _count, last_committed: _last, time_created: _created, ...shown } = found;
    return json(shown);
}

/** A record's status, its versions and a next version. */
export const answers: Answer[] = [
    // Every page of a record asks for the status first, so a refusal here refuses the record.
    get(EHR_STATUS, (asked) => refusal(asked) ?? fixture('ehr-status.json')),
    get(/extensions\/v1\/ehr\/([0-9a-f-]+)\/subject/, (asked) => refusal(asked) ?? subject(asked.parts[0])),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history/, fixture('ehr-status-history.json')),
    put(EHR_STATUS, done),
];

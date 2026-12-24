// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, problem, put, read, versionIn, type Answer } from '../answer.ts';

/** An EHR's status, below the root. */
const EHR_STATUS = /openehr\/v1\/ehr\/([0-9a-f-]+)\/ehr_status/;

/** An invented record the stub refuses the user, as a CDR does without a care relationship. */
export const REFUSED_EHR = 'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';

/** An invented record whose processing is restricted (GDPR Art. 18), which the stub refuses at every read. */
export const RESTRICTED_EHR = '5c0d8e17-3a9f-4b2e-8c7d-6f1e0a2b3368';

/** The CDR's refusal of a user with no care relationship. */
export const noCareRelationship = problem({
    title: 'Forbidden',
    status: 403,
    detail: 'refused-no-care-relationship',
    refusal: 'refused-no-care-relationship',
});

/** The CDR's refusal of a record under a restriction of processing. */
export const restricted = problem({
    type: 'https://example.org/problems/processing-restricted',
    title: 'Processing of this record is restricted',
    status: 403,
});

/** A record's status, its versions and a next version. */
export const answers: Answer[] = [
    // Every page of a record asks for the status first, so a refusal here refuses the record.
    get(EHR_STATUS, ({ parts, purpose, reason }) => {
        if (parts[0] === RESTRICTED_EHR) return restricted;
        // The access policy of the invented CDR admits a treatment with a reason, and no emergency.
        const admitted = purpose === 'TREAT' && reason !== '';
        return parts[0] === REFUSED_EHR && !admitted ? noCareRelationship : fixture('ehr-status-detailed.json');
    }),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history/, fixture('ehr-status-history.json')),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/version\/.+/, () =>
        versionIn('532', read('ehr-status-detailed.json')),
    ),
    put(EHR_STATUS, done),
];

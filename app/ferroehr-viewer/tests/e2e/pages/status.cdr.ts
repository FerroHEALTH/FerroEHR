// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, problem, put, read, versionIn, type Answer, type Reply } from '../answer.ts';
import { APART } from '../apart.ts';
import { records } from './patients.cdr.ts';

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

/** As much of the invented status as the stub changes. */
type Status = {
    subject: { external_ref: { id: { value: string }; namespace: string } };
    is_queryable: boolean;
    is_modifiable: boolean;
};

/**
 * The status of the record `ehr`: the invented one with that record's own subject and flags, and what
 * holds of the whole record in its header.
 */
function statusOf(ehr: string | undefined): Reply {
    const status = read<Status>('ehr-status-detailed.json');
    const reference = status.subject.external_ref;
    const apart = ehr === undefined ? undefined : APART[ehr];
    if (apart) {
        reference.id.value = apart.subject;
        reference.namespace = apart.namespace;
        status.is_queryable = apart.queryable;
        const headers: Record<string, string> = apart.notices ? { 'ferroehr-notices': apart.notices } : {};
        return { ...json(status), headers };
    }
    const found = records().rows.find(([one]) => one === ehr);
    if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
    [, , status.is_queryable, status.is_modifiable, reference.id.value, reference.namespace] = found;
    return json(status);
}

/** A record's status, its versions and a next version. */
export const answers: Answer[] = [
    // Every page of a record asks for the status first, so a refusal here refuses the record.
    get(EHR_STATUS, ({ parts, purpose, reason }) => {
        if (parts[0] === RESTRICTED_EHR) return restricted;
        // The access policy of the invented CDR admits a treatment with a reason, and no emergency.
        const admitted = purpose === 'TREAT' && reason !== '';
        return parts[0] === REFUSED_EHR && !admitted ? noCareRelationship : statusOf(parts[0]);
    }),
    // The one record whose status names the subject, and the others of the person in a header.
    get('openehr/v1/ehr', ({ search }) => {
        const found = Object.values(APART).find(
            ({ subject, namespace }) =>
                subject === search.get('subject_id') && namespace === search.get('subject_namespace'),
        );
        if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
        const link = `</ferroehr/rest/openehr/v1/ehr/${found.related}>; rel="related"`;
        return { ...fixture('ehr.json'), headers: found.related ? { link } : {} };
    }),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history/, fixture('ehr-status-history.json')),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/version\/.+/, () =>
        versionIn('532', read('ehr-status-detailed.json')),
    ),
    put(EHR_STATUS, done),
];

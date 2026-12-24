// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, json, post, problem, read, type Answer } from '../answer.ts';
import { ARCHIVED_EHR, ARCHIVED_SINCE, ARCHIVED_UNLISTED_EHR } from '../archived.ts';

/** What the viewer asks the patient list for. */
type PatientQuery = {
    name?: string;
    birth_date?: string;
    ehr_id?: string;
    subject_id?: string;
    subject_namespace?: string;
    needs_attention?: boolean;
    committed_since?: string;
    compositions_over?: number;
    not_archived?: boolean;
    offset: number;
    limit: number;
};

/** One invented patient of the fixture. */
type Patient = {
    ehr_id: string;
    time_created?: string;
    sex?: string;
    subject_id?: string;
    subject_namespace?: string;
    name?: string;
    birth_date?: string;
    is_queryable: boolean;
    is_modifiable: boolean;
    compositions: number;
    last_committed: string | null;
    archived_at?: string;
    person_archived_at?: string;
};

/** The row of the archived record, which a search by name finds beside the fixture's. */
export const archivedRow: Patient = {
    ehr_id: ARCHIVED_EHR,
    time_created: '2024-02-01T09:15:00Z',
    is_queryable: true,
    is_modifiable: true,
    subject_id: '****7711',
    subject_namespace: 'demographic',
    name: 'Quinn Archive',
    birth_date: '1949-05-17',
    sex: 'Female',
    compositions: 63,
    last_committed: '2025-01-14T10:05:00Z',
    archived_at: ARCHIVED_SINCE,
    person_archived_at: ARCHIVED_SINCE,
};

/** The page of the invented patients `query` finds, as the CDR answers it. */
function patientPage(query: PatientQuery) {
    const { patients } = read<{ patients: Patient[] }>('patients.json');
    const all = (query.name ? [...patients, archivedRow] : patients).filter(
        (patient) =>
            (!query.name || (patient.name ?? '').toLowerCase().includes(query.name.toLowerCase())) &&
            (!query.birth_date || patient.birth_date === query.birth_date) &&
            (!query.ehr_id || patient.ehr_id === query.ehr_id) &&
            (!query.subject_id || (patient.subject_id ?? '').slice(-4) === query.subject_id.slice(-4)) &&
            (!query.subject_namespace || patient.subject_namespace === query.subject_namespace) &&
            (!query.needs_attention || !(patient.is_queryable && patient.is_modifiable)) &&
            (!query.committed_since ||
                (patient.last_committed !== null && patient.last_committed >= query.committed_since)) &&
            (!query.not_archived || !(patient.archived_at || patient.person_archived_at)) &&
            (query.compositions_over === undefined || patient.compositions > query.compositions_over),
    );
    return { patients: all.slice(query.offset, query.offset + query.limit), total: all.length };
}

/** The patient list and its search, and a new EHR. */
export const answers: Answer[] = [
    post('extensions/v1/admin/patient-list', ({ body }) => {
        const query = JSON.parse(body) as PatientQuery;
        if (query.ehr_id === ARCHIVED_UNLISTED_EHR) return problem({ status: 403, title: 'Forbidden' });
        if (query.ehr_id === ARCHIVED_EHR) return json({ patients: [archivedRow], total: 1 });
        return json(patientPage(query));
    }),
    post('openehr/v1/ehr', fixture('ehr-created.json', 201)),
];

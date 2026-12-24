// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, post, read, type Answer } from '../answer.ts';

/** What the viewer asks the patient list for. */
type PatientQuery = {
    name?: string;
    birth_date?: string;
    ehr_id?: string;
    subject_id?: string;
    needs_attention?: boolean;
    committed_since?: string;
    compositions_over?: number;
    offset: number;
    limit: number;
};

/** One invented patient of the fixture. */
type Patient = {
    ehr_id: string;
    time_created: string;
    subject_id?: string;
    name?: string;
    birth_date?: string;
    is_queryable: boolean;
    is_modifiable: boolean;
    compositions: number;
    last_committed: string | null;
};

/** The page of the invented patients `query` finds, as the CDR answers it. */
function patientPage(query: PatientQuery) {
    const all = read<{ patients: Patient[] }>('patients.json').patients.filter(
        (patient) =>
            (!query.name || (patient.name ?? '').toLowerCase().includes(query.name.toLowerCase())) &&
            (!query.birth_date || patient.birth_date === query.birth_date) &&
            (!query.ehr_id || patient.ehr_id === query.ehr_id) &&
            (!query.subject_id || (patient.subject_id ?? '').slice(-4) === query.subject_id.slice(-4)) &&
            (!query.needs_attention || !(patient.is_queryable && patient.is_modifiable)) &&
            (!query.committed_since ||
                (patient.last_committed !== null && patient.last_committed >= query.committed_since)) &&
            (query.compositions_over === undefined || patient.compositions > query.compositions_over),
    );
    return { patients: all.slice(query.offset, query.offset + query.limit), total: all.length };
}

/** The patient list and its search, and a new EHR. */
export const answers: Answer[] = [
    post('extensions/v1/admin/patient-list', ({ body }) => json(patientPage(JSON.parse(body) as PatientQuery))),
    // Whom one EHR is about, to whoever may read it: no count and no commit time.
    get(/extensions\/v1\/ehr\/([0-9a-f-]+)\/subject/, ({ parts }) => {
        const found = read<{ patients: Patient[] }>('patients.json').patients.find((one) => one.ehr_id === parts[0]);
        if (!found) return json({ message: 'the stub CDR holds no such EHR' }, 404);
        const { compositions: _count, last_committed: _last, time_created: _created, ...subject } = found;
        return json(subject);
    }),
    post('openehr/v1/ehr', fixture('ehr-created.json', 201)),
];

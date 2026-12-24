// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Patients.tsx` in English. */
export const patients = {
    title: 'Patients',
    open: 'Open record',
    copyEhrId: 'Copy EHR id',
    copied: 'The EHR id is on the clipboard.',
    newEhr: 'New EHR',
    importExtract: 'Import EHR Extract',
    line: 'Find a record by name, birth date, subject id or EHR id. Every search and every record you open is logged.',
    find: 'Find a patient',
    search: 'Name, birth date, subject id or EHR id',
    caption: 'The EHRs of the CDR, newest first',
    patient: 'Patient',
    born: 'Born',
    sex: 'Sex',
    subject: 'Subject',
    ehrId: 'EHR id',
    compositions: 'Compositions',
    lastCommit: 'Last commit',
    status: 'Status',
    needsAttention: 'Needs attention',
    leaveOutArchived: 'Not archived',
    archived: 'Archived',
    personArchived: 'Person archived',
    lastTwoDays: 'Last 2 days',
    overHundred: 'Over 100',
    clearFilter: 'Clear filter',
    queryable: 'Queryable',
    notQueryable: 'Not queryable',
    notModifiable: 'Not modifiable',
    noCard: 'No demographics',
    subjectLabel: 'the subject id of EHR {ehr}',
    revealRefused: 'The CDR did not reveal the subject id.',
    none: 'The CDR holds no EHR yet.',
    noMatch: 'No patient matches this search.',
    unsearchable:
        'This CDR cannot search by date of birth: its configuration does not say where it is. Search by the name alone, the subject id or the EHR id.',
    restrictedLine: 'Records under a restriction of processing (GDPR Art. 18) are not listed or found here.',
    closed: 'Open a record by its EHR id. The CDR gives the list of patients and its search to its administrator.',
    byIdLine: 'Such as 7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821. Every record you open is logged.',
    noId: 'This is no EHR id.',
    tooBroad: 'This search matches too many patients. Give more of the name or the date of birth.',
    count: { one: '{count} EHR', other: '{count} EHRs' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    patients: 'Patients',
};

declare module '@/lang/compose' {
    interface PageMessages {
        patients: typeof patients;
    }
    interface PageNav {
        patients: string;
    }
}

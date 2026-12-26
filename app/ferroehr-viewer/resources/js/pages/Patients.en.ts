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
    caption: 'The listed records, newest first',
    patient: 'Patient',
    born: 'Born',
    sex: 'Sex',
    subject: 'Subject',
    ehrId: 'EHR id',
    created: 'Created',
    status: 'Status',
    archived: 'Archived',
    clearFilter: 'Clear filter',
    queryable: 'Queryable',
    notQueryable: 'Not queryable',
    notModifiable: 'Not modifiable',
    noCard: 'No demographics',
    subjectLabel: 'the subject id of EHR {ehr}',
    revealRefused: 'The CDR did not reveal the subject id.',
    none: 'No record is listed.',
    noMatch: 'No listed record matches this search.',
    restrictedLine: 'Restricted, archived and not queryable records are not listed. Search for the EHR id to open one.',
    closed: 'Open a record by its EHR id. The CDR gives the list of patients and its search to its administrator.',
    byIdLine: 'Such as 7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821. Every record you open is logged.',
    noId: 'This is no EHR id.',
    tooBroad:
        'This search finds more than 50 people and shows the 50 added last. Give more of the name or the date of birth.',
    count: { one: '{count} listed record', other: '{count} listed records' },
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

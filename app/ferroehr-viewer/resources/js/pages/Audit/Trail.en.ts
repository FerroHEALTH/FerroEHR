// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Audit/Trail.tsx` in English. */
export const audit = {
    title: 'Audit trail',
    line: "The CDR's security audit trail, read through IHE ITI-81. Needs the CDR's admin role.",
    caption: 'Audit records',
    time: 'Time',
    principal: 'Principal',
    principalSearch: 'Principal…',
    export: 'Export',
    event: 'Event',
    action: 'Action',
    patient: 'Patient',
    outcome: 'Outcome',
    days: 'Days',
    failures: 'Failures',
    clearFilter: 'Clear filter',
    actions: { C: 'Create', R: 'Read', U: 'Update', D: 'Delete', E: 'Execute' },
    outcomes: { '0': 'Success', '4': 'Minor failure', '8': 'Serious failure', '12': 'Major failure' },
    patientIs: 'Patient: {patient}',
    everyPatient: 'Show the records of every patient',
    choosePatient: 'Choose a patient',
    choosePatientLine: 'Search by name, date of birth or identifier. The search is logged.',
    searchPatient: 'Search the patients',
    noPatient: 'No patient matches.',
    noIdentifier: 'This record names its patient by no identifier, so no audit record can be found by it.',
    sharedIdentifier:
        'Another patient has the same identifier from another issuer, and the search cannot tell the two apart. Show the records of every patient instead.',
    noCard: 'No demographics',
    unlisted: 'Not in the patient list',
    unplaced: 'The record does not say who issued this id',
    unread: 'Patient not read',
    none: 'No audit records match.',
    count: { one: '{count} record', other: '{count} records' },
    countOn: '{count} on {days}.',
    logged: 'Reading the audit trail is itself logged.',
    byCommand:
        'Whoever runs the CDR sees which records the Audit Record Repository refused, and offers them again, with',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    audit: 'Audit trail',
};

declare module '@/lang/compose' {
    interface PageMessages {
        audit: typeof audit;
    }
    interface PageNav {
        audit: string;
    }
}

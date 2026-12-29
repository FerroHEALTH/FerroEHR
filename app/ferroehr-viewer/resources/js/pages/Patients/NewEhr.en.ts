// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Patients/NewEhr.tsx` in English. */
export const newEhr = {
    title: 'New EHR',
    line: 'Create an EHR for a subject. Leave the subject empty to create an EHR with no subject.',
    namespace: 'Subject namespace',
    namespaceLine: "The issuer of the subject id, such as the hospital's patient number.",
    subject: 'Subject id',
    subjectPlaceholder: 'Patient number',
    subjectLine: 'Shown masked after save. The CDR refuses a second EHR for the same subject with 409.',
    ehrId: 'EHR id (optional)',
    ehrIdPlaceholder: 'Let the CDR choose a UUID',
    ehrIdError: 'An EHR id is a UUID, such as 7d44b88c-4199-4bad-97dc-d78268e01398.',
    status: 'Status',
    queryable: 'Queryable',
    queryableLine: 'The record shows in AQL results and cohorts.',
    modifiable: 'Modifiable',
    modifiableLine: 'New compositions can be committed.',
    create: 'Create EHR',
    cancel: 'Cancel',
    subjectErrors: {
        both: 'Give both the subject namespace and the subject id, or neither.',
        held: 'The CDR already holds an EHR for this subject, or this EHR id cannot be used.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    newEhr: 'New EHR',
};

/** What the shell says once after a write of this page. */
export const notices = {
    ehrCreated: 'The CDR created the EHR.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        newEhr: typeof newEhr;
    }
    interface PageNav {
        newEhr: string;
    }
}

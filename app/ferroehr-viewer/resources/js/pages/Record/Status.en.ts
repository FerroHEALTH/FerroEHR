// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Status.tsx` in English. */
export const ehrStatus = {
    tab: 'Status',
    title: 'EHR status',
    edit: 'Edit status',
    sheetTitle: 'Edit EHR status',
    versionLine: 'Version {number}, {date}, {committer}',
    queryable: 'Queryable',
    queryableLine: 'The record shows in AQL results and cohorts.',
    modifiable: 'Modifiable',
    modifiableLine: 'New compositions and versions can be committed.',
    subject: 'Subject',
    subjectUnread: 'there is one, but you may not read it here',
    ehrId: 'EHR id',
    created: 'Created',
    systemId: 'System',
    otherDetails: 'Other details',
    none: 'None',
    yes: 'Yes',
    no: 'No',
    versions: 'Versions',
    version: 'Version',
    committed: 'Committed',
    committer: 'Committer',
    change: 'Change',
    saves: 'Saves as version {next}, replacing version {current}.',
    savesNew: 'Saves as a new version.',
    namespace: 'Subject namespace',
    subjectId: 'Subject id',
    subjectKept: 'Leave empty to keep the stored id',
    subjectLine: 'The CDR keeps it without reading it.',
    reason: 'Reason for the change',
    save: 'Save',
    cancel: 'Cancel',
    stale: 'Someone saved a newer version since this sheet opened. Close it and open it again.',
    subjectErrors: {
        both: 'Give the subject namespace with a subject id.',
    } as Record<string, string>,
    reasonErrors: {
        reason: 'Say why the status changes.',
        reasonLength: 'Keep the reason under 500 characters.',
        reasonText: 'The reason takes letters without accents, digits and punctuation, and no double quote.',
    } as Record<string, string>,
    changes: {
        creation: 'Created with the EHR',
        amendment: 'Amendment',
        modification: 'Modification',
        synthesis: 'Synthesis',
        deleted: 'Deleted',
        attestation: 'Attestation',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    status: 'Status',
};

/** What the shell says once after a write of this page. */
export const notices = {
    statusSaved: 'The CDR saved the new version of the EHR status.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        ehrStatus: typeof ehrStatus;
    }
    interface PageNav {
        status: string;
    }
}

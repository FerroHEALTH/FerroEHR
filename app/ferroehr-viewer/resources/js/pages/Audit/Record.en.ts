// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Audit/Record.tsx` in English. */
export const auditRecord = {
    title: 'Audit record',
    heading: '{action}, {time}',
    line: 'An IHE BALP AuditEvent of the CDR, read as FHIR R4.',
    back: 'Audit trail',
    event: 'Event',
    kind: 'Type',
    operation: 'Operation',
    action: 'Action',
    time: 'Time',
    source: 'Source',
    requestId: 'Request id',
    outcomeLine: 'Outcome text',
    participants: 'Participants',
    who: 'Who',
    role: 'Role',
    requestor: 'Requestor',
    network: 'Network',
    yes: 'Yes',
    no: 'No',
    objects: 'Objects',
    object: 'Object',
    detail: 'Detail',
    patient: 'Patient',
    subject: 'Subject',
    noObjects: 'The record names no object.',
    document: 'Stored document',
    documentLine: "The patient's identifier and every query are masked.",
    logged: 'Reading this record is itself logged.',
};

/** The page's name in the breadcrumbs. */
export const nav = {
    auditRecord: 'Audit record',
};

declare module '@/lang/compose' {
    interface PageMessages {
        auditRecord: typeof auditRecord;
    }
    interface PageNav {
        auditRecord: string;
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Audit/Delivery.tsx` in English. */
export const auditDelivery = {
    title: 'Audit delivery',
    line: 'Every audit record goes to the Audit Record Repository over IHE ITI-20.',
    retry: 'Retry all now',
    retryLine:
        'A repository that cannot be reached is tried again by itself. Retry is for the parked records, which the CDR has stopped offering.',
    sinks: { fhir_feed: 'FHIR feed', syslog: 'Syslog' } as Record<string, string>,
    formats: {
        fhir_r4: 'FHIR R4 AuditEvent',
        dicom_syslog: 'DICOM audit message over syslog',
    } as Record<string, string>,
    destination: 'Destination',
    unconfigured: 'No longer configured',
    today: 'Delivered today',
    todayLine: 'Since midnight UTC',
    last: 'Last {date}',
    waiting: 'Waiting',
    oldest: 'Oldest from {date}',
    nothingWaits: 'Nothing waits',
    parkedCount: 'Parked',
    parkedLine: 'Not offered again until you retry',
    failing: 'The repository does not take records',
    failures: {
        connection: 'No connection could be made.',
        tls_handshake: 'The TLS handshake failed. Check the certificates.',
        timeout: 'The repository did not answer in time.',
        write: 'The connection broke while sending.',
        not_sent: 'The record could not be sent.',
        credentials: 'The CDR has no usable credentials for the repository.',
        status: 'The repository answered {status}.',
    } as Record<string, string>,
    failedAt: 'Last tried {date}.',
    format: 'Format',
    certificate: 'Client certificate',
    validTo: 'Valid to {date}',
    noCertificate: 'None',
    kept: 'The CDR keeps its own copy of each record for {period}.',
    keptAlways: 'The CDR keeps its own copy of each record without end.',
    noSinks: 'The CDR is configured to deliver to no repository.',
    parked: 'Parked records',
    parkedTable: 'The records the CDR has parked, oldest first',
    noParked: 'No record is parked.',
    log: 'Log',
    logs: { system: 'Audit trail', access_log: 'Access log' } as Record<string, string>,
    record: 'Record',
    sink: 'Sink',
    reason: 'Reason',
    reasons: {
        unrenderable: 'It could not be written in the format',
        refused: 'The repository refused it',
        reaped: 'Its retention ended before it was delivered',
        tombstoned: 'It was erased before it was delivered',
    } as Record<string, string>,
    since: 'Parked',
    asked: 'Retry asked',
    showAll: 'Show all {count}',
};

/** The pages' names in the sidebar and the breadcrumbs. */
export const nav = {
    auditRecords: 'Records',
    auditDelivery: 'Delivery',
};

export const notices = {
    auditRetried: 'The CDR offers every parked record again.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        auditDelivery: typeof auditDelivery;
    }
    interface PageNav {
        auditRecords: string;
        auditDelivery: string;
    }
}

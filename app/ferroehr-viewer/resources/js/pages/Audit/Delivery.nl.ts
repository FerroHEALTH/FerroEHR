// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Delivery.en';

/** The words of `pages/Audit/Delivery.tsx` in Dutch. */
export const auditDelivery: typeof en.auditDelivery = {
    title: 'Auditaflevering',
    line: 'Elk auditrecord gaat via IHE ITI-20 naar de Audit Record Repository.',
    retry: 'Alles nu opnieuw',
    retryLine:
        'Een repository die niet bereikbaar is, wordt vanzelf opnieuw geprobeerd. Opnieuw is voor de geparkeerde records, die het CDR niet meer aanbiedt.',
    sinks: { fhir_feed: 'FHIR-feed', syslog: 'Syslog' },
    formats: { fhir_r4: 'FHIR R4 AuditEvent', dicom_syslog: 'DICOM-auditbericht via syslog' },
    destination: 'Bestemming',
    unconfigured: 'Niet meer ingesteld',
    today: 'Vandaag afgeleverd',
    todayLine: 'Sinds middernacht UTC',
    last: 'Laatste {date}',
    waiting: 'Wachtend',
    oldest: 'Oudste van {date}',
    nothingWaits: 'Er wacht niets',
    parkedCount: 'Geparkeerd',
    parkedLine: 'Pas weer aangeboden als u opnieuw kiest',
    failing: 'De repository neemt geen records aan',
    failures: {
        connection: 'Er kwam geen verbinding tot stand.',
        tls_handshake: 'De TLS-handshake mislukte. Controleer de certificaten.',
        timeout: 'De repository antwoordde niet op tijd.',
        write: 'De verbinding brak tijdens het verzenden.',
        not_sent: 'Het record kon niet worden verzonden.',
        credentials: 'Het CDR heeft geen bruikbare inloggegevens voor de repository.',
        status: 'De repository antwoordde {status}.',
    },
    failedAt: 'Laatst geprobeerd {date}.',
    format: 'Formaat',
    certificate: 'Clientcertificaat',
    validTo: 'Geldig tot {date}',
    noCertificate: 'Geen',
    kept: 'Het CDR bewaart zijn eigen kopie van elk record {period}.',
    keptAlways: 'Het CDR bewaart zijn eigen kopie van elk record zonder einde.',
    noSinks: 'Het CDR is niet ingesteld om aan een repository te leveren.',
    parked: 'Geparkeerde records',
    parkedTable: 'De records die het CDR heeft geparkeerd, oudste eerst',
    noParked: 'Er is geen record geparkeerd.',
    log: 'Log',
    logs: { system: 'Auditlog', access_log: 'Toegangslog' },
    record: 'Record',
    sink: 'Kanaal',
    reason: 'Reden',
    reasons: {
        unrenderable: 'Het kon niet in het formaat worden geschreven',
        refused: 'De repository weigerde het',
        reaped: 'De bewaartermijn eindigde voor de aflevering',
        tombstoned: 'Het is gewist voor de aflevering',
    },
    since: 'Geparkeerd',
    asked: 'Opnieuw gevraagd',
    showAll: 'Toon alle {count}',
};

/** The pages' names in the sidebar and the breadcrumbs, in Dutch. */
export const nav: typeof en.nav = {
    auditRecords: 'Records',
    auditDelivery: 'Aflevering',
};

export const notices: typeof en.notices = {
    auditRetried: 'Het CDR biedt elk geparkeerd record opnieuw aan.',
};

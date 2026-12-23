// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Record.en';

/** The words of `pages/Audit/Record.tsx` in Dutch. */
export const auditRecord: typeof en.auditRecord = {
    title: 'Auditrecord',
    heading: '{action}, {time}',
    line: 'Een IHE BALP AuditEvent van het CDR, gelezen als FHIR R4.',
    back: 'Audittrail',
    event: 'Gebeurtenis',
    kind: 'Type',
    operation: 'Operatie',
    action: 'Actie',
    time: 'Tijd',
    source: 'Bron',
    requestId: 'Verzoek-id',
    outcomeLine: 'Uitkomsttekst',
    participants: 'Deelnemers',
    who: 'Wie',
    role: 'Rol',
    requestor: 'Aanvrager',
    network: 'Netwerk',
    yes: 'Ja',
    no: 'Nee',
    objects: 'Objecten',
    object: 'Object',
    detail: 'Detail',
    patient: 'Patiënt',
    subject: 'Onderwerp',
    noObjects: 'Het record noemt geen object.',
    document: 'Opgeslagen document',
    documentLine: 'Het identificatienummer van de patiënt en elke zoekvraag zijn afgeschermd.',
    logged: 'Het lezen van dit record wordt zelf ook gelogd.',
};

export const nav: typeof en.nav = {
    auditRecord: 'Auditrecord',
};

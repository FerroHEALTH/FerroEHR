// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Trail.en';

/** The words of `pages/Audit/Trail.tsx` in Dutch. */
export const audit: typeof en.audit = {
    title: 'Audittrail',
    line: 'De beveiligingsaudittrail van het CDR, gelezen via IHE ITI-81. Vraagt de beheerdersrol van het CDR.',
    caption: 'Auditrecords',
    time: 'Tijd',
    principal: 'Gebruiker',
    principalSearch: 'Gebruiker…',
    export: 'Exporteren',
    event: 'Gebeurtenis',
    action: 'Actie',
    patient: 'Patiënt',
    outcome: 'Uitkomst',
    days: 'Dagen',
    failures: 'Mislukt',
    clearFilter: 'Filter wissen',
    actions: { C: 'Aanmaken', R: 'Lezen', U: 'Wijzigen', D: 'Verwijderen', E: 'Uitvoeren' },
    outcomes: { '0': 'Gelukt', '4': 'Kleine fout', '8': 'Ernstige fout', '12': 'Grote fout' },
    patientIs: 'Patiënt: {patient}',
    everyPatient: 'Toon de records van elke patiënt',
    choosePatient: 'Kies een patiënt',
    choosePatientLine: 'Zoek op naam, geboortedatum of identificatienummer. De zoekopdracht wordt gelogd.',
    searchPatient: 'Patiënten zoeken',
    noPatient: 'Geen patiënt gevonden.',
    noIdentifier:
        'Dit dossier noemt zijn patiënt met geen identificatienummer, dus er is geen auditrecord op te vinden.',
    noCard: 'Geen demografie',
    unlisted: 'Niet in de patiëntenlijst',
    unread: 'Patiënt niet gelezen',
    none: 'Geen auditrecords gevonden.',
    count: { one: '{count} record', other: '{count} records' },
    countOn: '{count} op {days}.',
    logged: 'Het lezen van de audittrail wordt zelf ook gelogd.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    audit: 'Audittrail',
};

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
    sharedIdentifier:
        'Een andere patiënt heeft hetzelfde nummer van een andere uitgever, en de zoekopdracht kan de twee niet uit elkaar houden. Toon in plaats daarvan de records van elke patiënt.',
    noCard: 'Geen demografie',
    unlisted: 'Niet in de patiëntenlijst',
    unplaced: 'Het logbericht zegt niet wie dit nummer uitgaf',
    unread: 'Patiënt niet gelezen',
    none: 'Geen auditrecords gevonden.',
    count: { one: '{count} record', other: '{count} records' },
    countOn: '{count} op {days}.',
    logged: 'Het lezen van de audittrail wordt zelf ook gelogd.',
    byCommand:
        'Wie het CDR beheert, ziet welke records de Audit Record Repository weigerde, en biedt die opnieuw aan, met',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    audit: 'Audittrail',
};

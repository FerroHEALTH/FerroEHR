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
    noCard: 'Geen demografie',
    unlisted: 'Niet in de patiëntenlijst',
    unplaced: 'Het logbericht zegt niet wie dit nummer uitgaf',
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Patients.en';

/** The words of `pages/Patients.tsx` in Dutch. */
export const patients: typeof en.patients = {
    title: 'Patiënten',
    open: 'Dossier openen',
    copyEhrId: 'EHR-id kopiëren',
    copied: 'Het EHR-id staat op het klembord.',
    newEhr: 'Nieuw EHR',
    importExtract: 'EHR Extract importeren',
    line: 'Zoek een dossier op naam, geboortedatum, subject-id of EHR-id. Elke zoekopdracht en elk dossier dat u opent wordt vastgelegd.',
    find: 'Patiënt zoeken',
    search: 'Naam, geboortedatum, subject-id of EHR-id',
    caption: 'De EHR’s van het CDR, nieuwste eerst',
    patient: 'Patiënt',
    born: 'Geboren',
    sex: 'Geslacht',
    subject: 'Subject',
    ehrId: 'EHR-id',
    compositions: 'Composities',
    lastCommit: 'Laatste commit',
    status: 'Status',
    needsAttention: 'Vraagt aandacht',
    leaveOutArchived: 'Niet gearchiveerd',
    archived: 'Gearchiveerd',
    personArchived: 'Persoon gearchiveerd',
    lastTwoDays: 'Laatste 2 dagen',
    overHundred: 'Meer dan 100',
    clearFilter: 'Filter wissen',
    queryable: 'Doorzoekbaar',
    notQueryable: 'Niet doorzoekbaar',
    notModifiable: 'Niet wijzigbaar',
    noCard: 'Geen persoonsgegevens',
    subjectLabel: 'het subject-id van EHR {ehr}',
    revealRefused: 'Het CDR gaf het subject-id niet vrij.',
    none: 'Het CDR bevat nog geen EHR.',
    noMatch: 'Geen patiënt past bij deze zoekopdracht.',
    unsearchable:
        'Dit CDR kan niet op geboortedatum zoeken: de configuratie zegt niet waar die staat. Zoek op alleen de naam, het subject-id of het EHR-id.',
    restrictedLine: 'Dossiers waarvan de verwerking is beperkt (AVG art. 18) staan hier niet en worden niet gevonden.',
    closed: 'Open een dossier met zijn EHR-id. Het CDR geeft de lijst van patiënten en het zoeken erin aan zijn beheerder.',
    byIdLine: 'Zoals 7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821. Elk dossier dat u opent wordt vastgelegd.',
    noId: 'Dit is geen EHR-id.',
    tooBroad: 'Deze zoekopdracht vindt te veel patiënten. Geef meer van de naam of de geboortedatum.',
    count: { one: '{count} EHR', other: '{count} EHR’s' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    patients: 'Patiënten',
};

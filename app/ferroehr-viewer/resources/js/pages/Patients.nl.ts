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
    caption: 'De dossiers in de lijst, nieuwste eerst',
    patient: 'Patiënt',
    born: 'Geboren',
    sex: 'Geslacht',
    subject: 'Subject',
    ehrId: 'EHR-id',
    created: 'Aangemaakt',
    status: 'Status',
    archived: 'Gearchiveerd',
    clearFilter: 'Filter wissen',
    queryable: 'Doorzoekbaar',
    notQueryable: 'Niet doorzoekbaar',
    notModifiable: 'Niet wijzigbaar',
    noCard: 'Geen persoonsgegevens',
    subjectLabel: 'het subject-id van EHR {ehr}',
    revealRefused: 'Het CDR gaf het subject-id niet vrij.',
    none: 'Er staat geen dossier in de lijst.',
    noMatch: 'Geen dossier in de lijst past bij deze zoekopdracht.',
    restrictedLine:
        'Beperkte, gearchiveerde en niet doorzoekbare dossiers staan niet in de lijst. Zoek op het EHR-id om er een te openen.',
    closed: 'Open een dossier met zijn EHR-id. Het CDR geeft de lijst van patiënten en het zoeken erin aan zijn beheerder.',
    byIdLine: 'Zoals 7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821. Elk dossier dat u opent wordt vastgelegd.',
    noId: 'Dit is geen EHR-id.',
    tooBroad:
        'Deze zoekopdracht vindt meer dan 50 mensen en toont de 50 die het laatst zijn toegevoegd. Geef meer van de naam of de geboortedatum.',
    count: { one: '{count} dossier in de lijst', other: '{count} dossiers in de lijst' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    patients: 'Patiënten',
};

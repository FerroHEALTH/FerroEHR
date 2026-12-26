// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './TemplateCompositions.en';

/** The words of `pages/TemplateCompositions.tsx` in Dutch. */
export const templateCompositions: typeof en.templateCompositions = {
    caption: 'De composities die met dit template zijn vastgelegd',
    search: 'Zoeken op patiënt',
    patient: 'Patiënt',
    composition: 'Compositie',
    start: 'Begintijd',
    composer: 'Auteur',
    version: 'Versie',
    period: 'Periode',
    periods: { all: 'Alle tijden', '7': 'Laatste 7 dagen', '30': 'Laatste 30 dagen', '365': 'Laatste 365 dagen' },
    clear: 'Filter wissen',
    open: 'Compositie openen',
    record: 'Dossier openen',
    noCard: 'Geen persoonsgegevens',
    notNamed: 'Het CDR noemt u deze patiënt niet',
    unnamed: 'Zonder naam',
    none: 'Nog geen compositie gebruikt dit template.',
    noMatch: 'Geen compositie past bij deze filters.',
    tooMany: 'De zoekopdracht vindt meer dan 20 patiënten. Typ meer van de naam, of een geboortedatum.',
    count: { one: '{count} compositie', other: '{count} composities' },
    today: '{count} vandaag',
    note: 'Deze lijst is een AQL-query die als u wordt uitgevoerd. Dossiers die u niet mag lezen ontbreken, en uw inzage wordt vastgelegd.',
};

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Composition.en';

/** The words of `pages/Record/Composition.tsx` in Dutch. */
export const composition: typeof en.composition = {
    nearby: 'Composities van dit dossier',
    reading: 'Lezen',
    document: 'Document',
    views: 'Weergaven van deze compositie',
    templateLine: 'Template {template}',
    versionOf: 'Versie {number} van {latest}',
    versions: 'Versies',
    setting: 'Zorgsetting',
    facility: 'Instelling',
    composer: 'Auteur',
    language: 'Taal',
    start: 'Begintijd',
    sources: 'Template en archetypes',
    format: 'Formaat',
    documentLabel: 'De compositie als {format}',
    loading: 'De compositie wordt uit het CDR gelezen…',
    deleted: 'Deze versie legt het verwijderen van de compositie vast en heeft dus geen inhoud.',
    empty: 'Deze entry legt geen waarde vast.',
    unnamed: 'Zonder naam',
    edit: 'Bewerken als nieuwe versie',
    deletedTitle: 'Verwijderde compositie',
    more: 'Meer',
    delete: 'Compositie verwijderen',
    deleteTitle: '{name} verwijderen?',
    deleteLine:
        'Het dossier bevat dan een verwijderde versie van deze compositie, en lijsten en queries tonen haar niet meer. Versie {number} en eventuele eerdere versies blijven leesbaar onder Versies.',
};

/** What the shell says once after a write of this page, in Dutch. */
export const notices: typeof en.notices = {
    compositionDeleted: 'Het CDR heeft de compositie verwijderd. Eerdere versies blijven leesbaar.',
};

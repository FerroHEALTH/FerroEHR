// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Directory.en';

/** The words of `pages/Record/Directory.tsx` and `DirectoryEdit.tsx` in Dutch. */
export const directory: typeof en.directory = {
    tab: 'Mappen',
    title: 'Mappen',
    folders: 'Mappen',
    version: 'Versie {number}',
    olderLine: 'Dit is een oudere versie.',
    current: 'Toon de huidige versie',
    path: 'Toon één map via het pad',
    pathShow: 'Toon',
    pathMissing: 'Geen map heeft dit pad.',
    references: { one: '{count} verwijzing', other: '{count} verwijzingen' },
    noReferences: 'Deze map bevat geen verwijzingen.',
    composition: 'Compositie',
    template: 'Template',
    committed: 'Vastgelegd',
    unknown: 'Geen compositie van dit dossier',
    unnamed: 'Het CDR gaf de namen van de composities niet, dus elke verwijzing toont haar id.',
    none: 'Dit dossier heeft geen mappen.',
    versions: 'Versies van de mappen',
    versionHead: 'Versie',
    committer: 'Vastgelegd door',
    actions: 'Acties',
    currentMark: '(huidig)',
    system: 'Het CDR',
    showOlder: 'Toon oudere versies',
    restore: 'Herstellen…',
    restoreTitle: 'Versie {number} herstellen?',
    restoreLine: 'Het CDR bewaart de mappen ervan als nieuwe versie. De versies ertussen blijven bestaan.',
    restoreConfirm: 'Herstellen',
    edit: 'Mappen bewerken',
    back: 'Mappen',
    addTop: 'Hoofdmap toevoegen',
    addSub: 'Submap toevoegen',
    remove: 'Deze map verwijderen',
    move: 'Deze map verplaatsen',
    steps: {
        up: 'Omhoog',
        down: 'Omlaag',
        in: 'Naar de map erboven',
        out: 'Uit de map halen',
    },
    name: 'Naam van de map',
    editLine:
        'Sleep een map om die te verplaatsen, of gebruik het menu. Een verwijzing naar een compositie gaat met de map mee; een map verwijderen verwijdert nooit een compositie.',
    empty: 'Er zijn geen mappen onder de hoofdmap.',
    savesAs: 'Bewaart als',
    replaces: 'Vervangt',
    versionValue: 'versie {number}',
    reason: 'Reden',
    save: 'Versie {number} bewaren',
    saveNew: 'Nieuwe versie bewaren',
    cancel: 'Annuleren',
    stale: 'Iemand heeft intussen een nieuwere versie bewaard. Open de mappen opnieuw.',
    unfit: 'Deze mappen passen niet bij de versie die u opende. Open de mappen opnieuw.',
    nameError: 'Geef deze map een naam.',
    reasonErrors: {
        reason: 'Zeg waarom de mappen wijzigen.',
        reasonLength: 'Houd de reden onder 500 tekens.',
        reasonText: 'De reden bevat letters zonder accenten, cijfers en leestekens, en geen dubbel aanhalingsteken.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    directory: 'Mappen',
    editDirectory: 'Mappen bewerken',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    directoryRestored: 'Het CDR heeft de oudere versie als nieuwe bewaard.',
    directorySaved: 'Het CDR heeft de nieuwe versie van de mappen bewaard.',
};

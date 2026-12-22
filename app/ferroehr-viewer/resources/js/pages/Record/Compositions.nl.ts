// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Compositions.en';

/** The words of `pages/Record/Compositions.tsx` in Dutch. */
export const compositions: typeof en.compositions = {
    tab: 'Composities',
    caption: 'De composities van dit dossier',
    search: 'Composities filteren op naam',
    composition: 'Compositie',
    template: 'Template',
    composer: 'Auteur',
    start: 'Begintijd',
    version: 'Versie',
    open: 'Compositie openen',
    versions: 'Versies',
    copyUid: 'Versie-id kopiëren',
    copied: 'Het versie-id staat op het klembord.',
    clear: 'Filter wissen',
    none: 'Dit dossier bevat nog geen compositie.',
    noMatch: 'Geen compositie past bij deze filters.',
    newComposition: 'Nieuwe compositie',
    unnamed: 'Zonder naam',
    count: { one: '{count} compositie', other: '{count} composities' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    compositions: 'Composities',
};

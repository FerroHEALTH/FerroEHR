// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Compositions.tsx` in English. */
export const compositions = {
    tab: 'Compositions',
    caption: 'The compositions of this record',
    search: 'Filter compositions by name',
    composition: 'Composition',
    template: 'Template',
    composer: 'Composer',
    start: 'Start time',
    version: 'Version',
    open: 'Open composition',
    versions: 'Versions',
    copyUid: 'Copy version id',
    copied: 'The version id is on the clipboard.',
    clear: 'Clear filter',
    none: 'This record holds no composition yet.',
    noMatch: 'No composition matches these filters.',
    newComposition: 'New composition',
    unnamed: 'Unnamed',
    count: { one: '{count} composition', other: '{count} compositions' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    compositions: 'Compositions',
};

declare module '@/lang/compose' {
    interface PageMessages {
        compositions: typeof compositions;
    }
    interface PageNav {
        compositions: string;
    }
}

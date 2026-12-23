// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Tags.en';

/** The words of `pages/Record/Tags.tsx` in Dutch. */
export const tags: typeof en.tags = {
    tab: 'Tags',
    title: 'Tags',
    line: 'Elke tag in dit dossier, op een compositie of op de EHR-status. Een tag blijft over versies heen en legt geen versie vast.',
    caption: 'De item-tags van dit dossier',
    filter: 'Filter op sleutel of waarde',
    tagged: 'Getagd object',
    key: 'Sleutel',
    value: 'Waarde',
    on: 'Op',
    object: 'Object',
    path: 'Pad',
    kinds: { composition: 'Compositie', ehrStatus: 'EHR-status', directory: 'Mappen', unknown: 'Ander object' },
    version: '{name} v{number}',
    unnamed: 'Een compositie',
    clear: 'Filters wissen',
    none: 'Dit dossier heeft geen tags.',
    noMatch: 'Geen tag past bij het filter.',
    set: 'Tag zetten',
    dialogLine: 'Een tag is een sleutel en een waarde op een compositie of de EHR-status. Hij legt geen versie vast.',
    target: 'Op',
    keyLine: 'Letters, cijfers, punt en koppelteken.',
    cancel: 'Annuleren',
    submit: 'Tag zetten',
    remove: 'Tag verwijderen',
    removeTitle: 'De tag {key} verwijderen?',
    removeLine:
        'Elke tag onder deze sleutel op {object} verdwijnt. Een tag legt geen versie vast, dus geen versie bewaart hem.',
    removeConfirm: 'Verwijderen',
    errors: {
        on: 'Kies waar de tag op staat.',
        key: 'Vul een sleutel in.',
        keyLength: 'Een sleutel is hoogstens 100 tekens.',
        keyText: 'Een sleutel bevat letters, cijfers, punt en koppelteken.',
        valueLength: 'Een waarde is hoogstens 500 tekens.',
        target: 'De tag noemt geen object dat het CDR kent.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    tags: 'Tags',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    tagRemoved: 'Het CDR heeft de tag verwijderd.',
    tagSet: 'Het CDR heeft de tag gezet.',
};

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Templates.en';

/** The words of `pages/Templates.tsx` in Dutch. */
export const templates: typeof en.templates = {
    upload: 'Een template uploaden',
    title: 'Templates',
    line: 'De operationele templates waartegen het CDR elke compositie valideert.',
    search: 'Filter op id of concept',
    caption: 'De templates van het CDR, op id',
    id: 'Template-id',
    concept: 'Concept',
    adl: 'ADL',
    archetypes: 'Archetypes',
    compositions: 'Composities',
    uploaded: 'Geüpload',
    inUse: 'In gebruik',
    used: 'Gebruikt door een compositie',
    unused: 'Door geen gebruikt',
    clearFilter: 'Filter wissen',
    unknown: 'onbekend',
    unknownTitle: 'Het CDR beantwoordde deze telling niet.',
    open: 'Template openen',
    none: 'Het CDR bevat nog geen template.',
    noMatch: 'Geen template past bij dit filter.',
    reads: 'De telling en “In gebruik” gaan over de composities die u mag lezen, in bevraagbare dossiers.',
    count: { one: '{count} template', other: '{count} templates' },
};

export const nav: typeof en.nav = {
    definitions: 'Definities',
    templates: 'Templates',
};

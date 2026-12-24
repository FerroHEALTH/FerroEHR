// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Archetype.en';

/** The words of `pages/Archetype.tsx` in Dutch. */
export const archetype: typeof en.archetype = {
    usedBy: { one: 'gebruikt door {count} template', other: 'gebruikt door {count} templates' },
    download: 'ADL downloaden',
    definition: 'Definitie',
    treeLabel: 'De knopen van het archetype',
    parts: { protocol: 'Protocol', state: 'Toestand' } as Record<string, string>,
    type: 'RM-type',
    occurs: 'Voorkomen',
    units: 'Eenheden',
    range: 'Bereik',
    values: 'Waarden',
    to: 'tot',
    description: 'Beschrijving',
    slot: 'Slot',
    slotLine: 'Een ander archetype vult deze knoop.',
    repeats: 'Herhaalt de knoop op',
    templates: 'Gebruikt door templates',
    template: 'Template',
    compositions: 'Composities die u mag lezen',
    unknown: 'onbekend',
    unknownTitle: 'Het CDR beantwoordde deze telling niet.',
    noTemplates: 'Geen template gebruikt dit archetype.',
    purpose: 'Doel',
    author: 'Auteur',
    languages: 'Talen',
    licence: 'Licentie',
};

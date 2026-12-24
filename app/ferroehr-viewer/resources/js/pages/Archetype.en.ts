// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Archetype.tsx` in English. */
export const archetype = {
    usedBy: { one: 'used by {count} template', other: 'used by {count} templates' },
    download: 'Download ADL',
    definition: 'Definition',
    treeLabel: 'The nodes of the archetype',
    parts: { protocol: 'Protocol', state: 'State' } as Record<string, string>,
    type: 'RM type',
    occurs: 'Occurs',
    units: 'Units',
    range: 'Range',
    values: 'Values',
    to: 'to',
    description: 'Description',
    slot: 'Slot',
    slotLine: 'Another archetype fills this node.',
    repeats: 'Repeats the node at',
    templates: 'Used by templates',
    template: 'Template',
    compositions: 'Compositions you may read',
    unknown: 'unknown',
    unknownTitle: 'The CDR did not answer this count.',
    noTemplates: 'No template uses this archetype.',
    purpose: 'Purpose',
    author: 'Author',
    languages: 'Languages',
    licence: 'Licence',
};

declare module '@/lang/compose' {
    interface PageMessages {
        archetype: typeof archetype;
    }
}

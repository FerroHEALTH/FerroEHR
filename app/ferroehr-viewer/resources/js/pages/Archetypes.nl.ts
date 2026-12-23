// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Archetypes.en';

/** The words of `pages/Archetypes.tsx` in Dutch. */
export const archetypes: typeof en.archetypes = {
    upload: 'Een archetype uploaden',
    title: 'Archetypes',
    line: 'De archetypes in het CDR, ADL 1.4 en ADL 2.',
    search: 'Filter op id of concept',
    caption: 'De archetypes van het CDR, op id',
    id: 'Archetype-id',
    concept: 'Concept',
    adl: 'ADL',
    templates: 'Templates',
    lifecycle: 'Levenscyclus',
    uploaded: 'Geüpload',
    inUse: 'In gebruik',
    used: 'Gebruikt door een template',
    unused: 'Door geen gebruikt',
    clearFilter: 'Filter wissen',
    open: 'Archetype openen',
    none: 'Het CDR bevat nog geen archetype.',
    noMatch: 'Geen archetype past bij dit filter.',
    count: { one: '{count} archetype', other: '{count} archetypes' },
    states: {
        unmanaged: 'Onbeheerd',
        initial: 'Initieel',
        draft: 'Concept',
        in_development: 'In ontwikkeling',
        release_candidate: 'Releasekandidaat',
        published: 'Gepubliceerd',
        rejected: 'Afgewezen',
        deprecated: 'Verouderd',
    } as Record<string, string>,
};

export const nav: typeof en.nav = {
    archetypes: 'Archetypes',
};

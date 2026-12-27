// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Archetypes.tsx` in English. */
export const archetypes = {
    upload: 'Upload an archetype',
    title: 'Archetypes',
    line: 'The archetypes the CDR holds, ADL 1.4 and ADL 2.',
    search: 'Filter by id',
    caption: 'The archetypes of the CDR, by id',
    id: 'Archetype id',
    adl: 'ADL',
    clearFilter: 'Clear filter',
    open: 'Open archetype',
    none: 'The CDR holds no archetype yet.',
    noMatch: 'No archetype matches this filter.',
    count: { one: '{count} archetype', other: '{count} archetypes' },
    states: {
        unmanaged: 'Unmanaged',
        initial: 'Initial',
        draft: 'Draft',
        in_development: 'In development',
        release_candidate: 'Release candidate',
        published: 'Published',
        rejected: 'Rejected',
        deprecated: 'Deprecated',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    archetypes: 'Archetypes',
};

declare module '@/lang/compose' {
    interface PageMessages {
        archetypes: typeof archetypes;
    }
    interface PageNav {
        archetypes: string;
    }
}

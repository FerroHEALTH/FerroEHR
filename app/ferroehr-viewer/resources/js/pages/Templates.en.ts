// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Templates.tsx` in English. */
export const templates = {
    upload: 'Upload a template',
    title: 'Templates',
    line: 'The operational templates the CDR validates every composition against.',
    search: 'Filter by id or concept',
    caption: 'The templates of the CDR, by id',
    id: 'Template id',
    concept: 'Concept',
    adl: 'ADL',
    archetypes: 'Archetypes',
    compositions: 'Compositions',
    uploaded: 'Uploaded',
    inUse: 'In use',
    used: 'Used by a composition',
    unused: 'Used by none',
    clearFilter: 'Clear filter',
    unknown: 'unknown',
    unknownTitle: 'The CDR did not answer this count.',
    open: 'Open template',
    none: 'The CDR holds no template yet.',
    noMatch: 'No template matches this filter.',
    reads: 'The count and “In use” cover the compositions you may read, in records that are queryable.',
    count: { one: '{count} template', other: '{count} templates' },
};

/** The page's name in the sidebar and the breadcrumbs, and its group's. */
export const nav = {
    definitions: 'Definitions',
    templates: 'Templates',
};

declare module '@/lang/compose' {
    interface PageMessages {
        templates: typeof templates;
    }
    interface PageNav {
        definitions: string;
        templates: string;
    }
}

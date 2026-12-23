// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Terminology.tsx` in English. */
export const lookUp = {
    title: 'Terminology',
    line: 'Look a code up in the terminology server the CDR validates coded text against.',
    unserved: {
        '404': 'The CDR does not know this code system, or its terminology extension is off (api.terminology).',
    } as Record<string, string>,
    term: 'Code or text',
    look: 'Look up',
    matches: 'Matches',
    count: { one: '{count} concept', other: '{count} concepts' },
    code: 'Code',
    text: 'Preferred term',
    status: 'Status',
    active: 'Active',
    inactive: 'Inactive',
    none: 'No concept matches.',
    open: 'Open concept',
    hierarchy: 'Hierarchy',
    copy: 'Copy code',
    noText: 'No term',
    parents: 'Parents',
    children: 'Children',
    language: 'Name ({language})',
    name: 'Other name',
};

/** The page's names in the sidebar and the breadcrumbs. */
export const nav = {
    lookUp: 'Look up',
};

declare module '@/lang/compose' {
    interface PageMessages {
        lookUp: typeof lookUp;
    }
    interface PageNav {
        lookUp: string;
    }
}

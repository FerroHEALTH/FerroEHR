// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/AccessLog.tsx` in English. */
export const accessLog = {
    tab: 'Access log',
    title: 'Access log',
    line: 'Who accessed this record, as FerroEHR recorded it. Your reading of this log is itself recorded.',
    caption: 'The accesses, {period}, newest first',
    recorded: 'Recorded',
    accessor: 'Accessor',
    action: 'Action',
    reached: 'Reached',
    outcome: 'Outcome',
    open: 'Open',
    openEntry: 'Open the entry recorded {date}',
    ground: 'Ground',
    exceptional: 'Justified or emergency',
    own: 'Include the person’s own reads',
    clear: 'Clear filters',
    export: 'Export the whole log',
    none: 'The CDR lists no access, {period}.',
    noneMatch: 'No access matches the filters.',
    noneButOwn: 'Only the person’s own reads, {period}. Include them to see them.',
    countOf: '{count} of {total} accesses',
    count: { one: '{count} access', other: '{count} accesses' },
    period: 'Period',
    ownPeriod: 'Own period',
    clearPeriod: 'Back to the last 30 days',
    periodNames: {
        '30': 'Last 30 days',
        '90': 'Last 90 days',
        '365': 'Last year',
        all: 'Everything',
        own: 'Own period',
    } as Record<string, string>,
    periodWords: {
        '30': 'last 30 days',
        '90': 'last 90 days',
        '365': 'last year',
        all: 'everything the CDR holds',
    } as Record<string, string>,
    parts: 'Parts of this period',
    newer: 'Newer accesses',
    older: 'Older accesses',
    partOf: 'Accesses {first} to {last}, {period}. There can be older ones.',
    lastPart: 'Accesses {first} to {last}, {period}. These are the oldest.',
    filtersPart: 'The filters narrow this part, not the whole period.',
    removed: 'Removed {date}, its retention ended',
    tombstone: 'Entry removed',
    person: 'The person',
    unbound: 'Login {login}',
    unnamed: { hidden: 'No name you may read', failed: 'The name could not be read' },
    whole: 'Whole record',
    withheld: 'withheld',
    more: { one: '{count} more', other: '{count} more' },
    grounds: { justification: 'Justified', emergency: 'Emergency' },
    actions: {
        R: 'read',
        query: 'query',
        C: 'create',
        U: 'update',
        D: 'delete',
        export: 'export',
        import: 'import',
    } as Record<string, string>,
    outcomes: {
        granted: 'Permitted',
        'partially granted': 'Partly permitted',
        refused: 'Refused',
        failed: 'Failed',
    } as Record<string, string>,
    kinds: {
        person: 'Person',
        'delegated person': 'Person through a client',
        datasubject: 'The person',
        representative: 'Representative',
        'external person': 'Person of another organisation',
        organisation: 'Organisation',
        system: 'System',
    } as Record<string, string>,
    types: {
        COMPOSITION: 'Composition',
        EHR_STATUS: 'EHR status',
        EHR_ACCESS: 'Access settings',
        FOLDER: 'Directory',
        EHR: 'EHR',
        ACCESS_LOG_RECORD: 'Access log',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    accessLog: 'Access log',
};

declare module '@/lang/compose' {
    interface PageMessages {
        accessLog: typeof accessLog;
    }
    interface PageNav {
        accessLog: string;
    }
}

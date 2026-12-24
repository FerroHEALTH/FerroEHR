// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/AccessLog.tsx` in English. */
export const accessLog = {
    tab: 'Access log',
    title: 'Access log',
    line: 'Who accessed this record, as FerroEHR recorded it. Your reading of this log is itself recorded.',
    caption: 'The accesses of the last 30 days, newest first',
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
    none: 'No access in the last 30 days.',
    count: { one: '{count} access, last 30 days', other: '{count} accesses, last 30 days' },
    capped: 'The newest {count} accesses of the last 30 days are listed.',
    removed: 'Removed {date}, its retention ended',
    tombstone: 'Entry removed',
    person: 'The person',
    unbound: 'Login {login}',
    bound: 'A bound party',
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

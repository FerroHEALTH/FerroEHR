// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Dashboard.tsx` in English. */
export const dashboard = {
    title: 'Overview',
    line: 'EHRs and compositions count the records you may read that are queryable.',
    ehrs: 'EHRs',
    ehrsLine: '+{count} this week, each one a patient record',
    compositions: 'Compositions',
    compositionsLine: '+{count} today, every version kept',
    compositionsAll: 'Every version kept',
    templates: 'Templates',
    templatesLine: '{adl14} ADL 1.4 and {adl2} ADL 2',
    storedQueries: 'Stored queries',
    namespacesLine: { one: '{count} namespace', other: '{count} namespaces' },
    unread: 'Not read',
    committed: 'Compositions committed per day',
    committedLine: 'In the records you may read, by commit time',
    committedSeries: 'Committed',
    committedSummary: '{total} composition versions committed in the last {days} days.',
    committedUnread: 'The commit history could not be read.',
    byNamespace: 'Stored queries by namespace',
    noNamespace: 'No namespace',
    noQueries: 'The CDR holds no stored query.',
    attention: 'Needs attention',
    nothing: 'Nothing needs attention.',
    unreadItem: 'The {part} could not be read',
    statusItem: 'The CDR reports {status}',
    failed: 'Failed',
    notUp: 'Not up',
    parts: {
        ehrs: 'EHR count',
        compositions: 'composition count',
        templates: 'template list',
        storedQueries: 'stored query list',
        committed: 'commit history',
        server: 'CDR status',
    } as Record<string, string>,
    server: 'The CDR',
    serverStatus: 'Status',
    serverRelease: 'Release',
    serverRestApi: 'ITS-REST',
    up: 'Up',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    dashboard: 'Overview',
};

declare module '@/lang/compose' {
    interface PageMessages {
        dashboard: typeof dashboard;
    }
    interface PageNav {
        dashboard: string;
    }
}

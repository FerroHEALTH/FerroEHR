// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Queries/Stored.tsx` in English. */
export const stored = {
    title: 'Stored queries',
    line: 'Every stored query the CDR holds. A stored name and version never change.',
    caption: 'The stored queries of the CDR, by namespace and name',
    filter: 'Filter queries',
    clear: 'Clear filter',
    namespace: 'Namespace',
    noNamespace: 'No namespace',
    name: 'Name',
    version: 'Version',
    versions: 'Versions',
    parameters: 'Parameters',
    saved: 'Saved',
    run: 'Run',
    newQuery: 'New query',
    openInQuery: 'Open in Query',
    copyName: 'Copy qualified name',
    copied: 'The qualified name is on the clipboard.',
    deleteVersion: 'Delete this version…',
    none: 'The CDR holds no stored query yet.',
    noMatch: 'No stored query matches this filter.',
    count: '{queries} in {namespaces}',
    queries: { one: '{count} stored query', other: '{count} stored queries' },
    namespaces: { one: '{count} namespace', other: '{count} namespaces' },
    views: 'Views of this stored query',
    definition: 'Definition',
    facts: '{qualified} · {versions} · saved {saved}',
    versionCount: { one: '{count} version', other: '{count} versions' },
    aqlOf: 'AQL, version {version}',
    copy: 'Copy',
    noParameters: 'This query takes no parameters.',
    about: 'About',
    qualified: 'Qualified name',
    type: 'Type',
    whichVersion: 'Which version runs',
    latest: 'Latest version',
    latestLine: 'No version sent',
    prefix: 'Version prefix',
    prefixLine: 'Latest that matches',
    exact: 'Exact version',
    exactLine: 'Only this one',
    prefixHint: '1 or 1.1',
    exactHint: '1.1.0',
    whichFirst: 'Type a version to see its AQL.',
    parameter: 'Value of ${name}',
    aql: 'AQL',
    notRun: 'Run the query to see its rows.',
    request: 'Request',
    logged: 'The CDR logs every run.',
    isLatest: '{version} (latest)',
    compare: 'Compare',
    compareFrom: 'Older version',
    compareTo: 'Newer version',
    same: 'The two versions hold the same AQL.',
    deleteA: 'Delete a version…',
    deleteTitle: 'Delete {qualified} {version}?',
    deleteLine: 'Clients that call this version get 404 from now on. This cannot be undone.',
    deleteLast:
        'Clients that call this version get 404 from now on, and no version of the query stays. This cannot be undone.',
    deleteKept: 'Version {version} stays.',
    deleteType: 'Type the version to confirm:',
    deleteConfirm: 'Delete version',
    deleteWhich: 'Version to delete',
    errors: {
        prefix: 'A prefix is a major number, or a major and a minor number, such as 1 or 1.1.',
        exact: 'An exact version is major.minor.patch, such as 1.1.0.',
        none: 'The CDR holds no version of this query that matches.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    query: 'Query',
    storedQueries: 'Stored queries',
};

/** What the shell says once after a write of this page. */
export const notices = {
    queryVersionDeleted: 'The CDR deleted the stored query version.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        stored: typeof stored;
    }
    interface PageNav {
        query: string;
        storedQueries: string;
    }
}

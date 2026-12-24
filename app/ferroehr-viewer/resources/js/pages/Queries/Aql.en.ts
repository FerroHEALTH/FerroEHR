// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Queries/Aql.tsx` in English. */
export const query = {
    title: 'AQL',
    line: 'Write AQL and run it on the CDR. Every run is logged.',
    save: 'Save to the CDR',
    run: 'Run',
    file: 'query.aql',
    editor: 'AQL',
    openInBuild: 'Open in Build',
    notBuilt: 'Build opens only AQL it wrote itself.',
    changedByHand: 'You changed the AQL, so Build no longer has a form for it.',
    placeholder: 'SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c',
    valid: 'Valid AQL 1.1.',
    empty: 'Write a query to check it.',
    checking: 'Checking…',
    parametersNamed: { one: 'One parameter: {names}.', other: '{count} parameters: {names}.' },
    problems: { one: '{count} problem', other: '{count} problems' },
    at: 'Line {line}, column {column}',
    faults: {
        token: '{found} is no AQL.',
        unexpected: '{found} is not expected here.',
        ended: 'The query ends too early.',
        tooDeep: 'The query nests deeper than the CDR takes.',
    } as Record<string, string>,
    parameters: 'Parameters',
    noParameters: 'This query takes no parameters.',
    parameter: 'Value of ${name}',
    bindHint: 'Values are bound when you run. Quote a number to send it as text.',
    results: 'Results',
    ranMeta: '{rows} · page {page}',
    exports: { csv: 'Export CSV', json: 'Export JSON' },
    exportTooLarge: 'An export holds every row or none. If the query selects too many, narrow it or give it a LIMIT.',
    rows: { one: '{count} row', other: '{count} rows' },
    ownWindow: 'the query carries its own LIMIT',
    noRows: 'The query answered no rows.',
    noValue: 'no value',
    changed: 'These rows are of the query as you last ran it. You changed it since. Run it to see its own rows.',
    unordered: 'The query has no ORDER BY, so a page can repeat rows of another page or miss some.',
    notRun: 'Run the query to see its rows.',
    previous: 'Previous page',
    next: 'Next page',
    view: 'Results view',
    table: 'Table',
    chart: 'Chart',
    chartSummary: '{rows} rows over {x}.',
    chartBounded: {
        one: '{count} value with a bound such as < 5, or of an interval such as a mean, is in the table only.',
        other: '{count} values with a bound such as < 5, or of an interval such as a mean, are in the table only.',
    },
    chartUnplaced: {
        one: '{count} row with a date or an hour alone is in the table only.',
        other: '{count} rows with a date or an hour alone are in the table only.',
    },
    noCard: 'No demographics',
    saveTitle: 'Save to the CDR as a stored query',
    saveLine: 'A stored name and version never change; save a new version to change it.',
    namespace: 'Namespace',
    name: 'Name',
    version: 'Version',
    savesAs: 'Saves as {qualified} {version}',
    cancel: 'Cancel',
    saveConfirm: 'Save query',
    errors: {
        required: 'Write a query first.',
        long: 'The query is too long.',
        grammar: 'Use the letters a to z, digits, dot, dash and underscore.',
        reserved: 'The name aql is reserved.',
        name: 'Give the query a name.',
        version: 'Give the version as major.minor.patch, such as 1.0.0.',
        taken: 'The CDR already holds this version. Save a higher one.',
        refused: 'The CDR refused this AQL.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    aql: 'AQL',
};

/** What the shell says once after a write of this page. */
export const notices = {
    querySaved: 'The CDR saved the stored query.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        query: typeof query;
    }
    interface PageNav {
        aql: string;
    }
}

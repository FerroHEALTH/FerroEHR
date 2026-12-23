// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Queries/Build.tsx` in English. */
export const build = {
    title: 'Build',
    line: 'Build AQL from a template. The AQL shown is what Run sends.',
    template: 'Template',
    pickTemplate: 'Pick a template',
    templateLine: 'Operational template, ADL 1.4',
    noTemplates: 'The CDR holds no template.',
    returns: 'Returns',
    shapes: {
        points: 'Data points',
        compositions: 'Compositions',
        count: 'A count',
        ehrs: 'EHRs',
    } as Record<string, string>,
    shapeLines: {
        points: 'One row per value',
        compositions: 'One row per document',
        count: 'How many match',
        ehrs: 'A cohort of records',
    } as Record<string, string>,
    points: 'Data points',
    addPoint: 'Add a data point',
    removePoint: 'Remove {label}',
    noPoints: 'Add the data points the query reads.',
    conditions: 'Conditions',
    matchOf: 'Match, {legend}',
    matchAll: 'all',
    matchAny: 'any',
    addCondition: 'Add a condition',
    addGroup: 'Add a group',
    group: 'Group {number}',
    openAql: 'Open in AQL',
    removeCondition: 'Remove the condition on {label}',
    point: 'Data point',
    operator: 'Comparison',
    value: 'Value',
    unit: 'Unit',
    valueHint: 'Enter a number for a quantity, such as 140. Every value is sent as a parameter.',
    order: 'Order by time',
    orders: { newest: 'Newest first', oldest: 'Oldest first', none: 'No order' } as Record<string, string>,
    limit: 'Limit',
    aql: 'AQL',
    copy: 'Copy',
    copied: 'The AQL is copied.',
    notRun: 'Pick a template and run the query to see its rows.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    build: 'Build',
};

declare module '@/lang/compose' {
    interface PageMessages {
        build: typeof build;
    }
    interface PageNav {
        build: string;
    }
}

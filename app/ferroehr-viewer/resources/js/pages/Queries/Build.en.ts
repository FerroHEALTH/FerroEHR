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
        compositions: 'One row per document and matching entry',
        count: 'How many documents match',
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
    category: 'Category',
    document: 'the document itself',
    operator: 'Comparison',
    value: 'Value',
    unit: 'Unit',
    valueHint: 'Enter a number for a quantity, such as 140. Every value is sent as a parameter.',
    boundHint:
        'A value with a bound counts wherever it may meet the condition: "> 300" counts for "at least 350" and for "at most 350", since it can be either. List the value as a data point to see its bound. An approximate value, such as "~ 300", counts by its number.',
    lacks: {
        value: 'Fill in a value, or remove the condition. The query does not run without it.',
        number: 'Enter a number such as 7.5, with a decimal point.',
        unit: 'Give the unit. The template allows more than one, and numbers of two units do not compare.',
    } as Record<string, string>,
    unfinished: 'A condition is not complete, so the query does not run yet.',
    about: 'Entries about',
    aboutPatient: 'The patient',
    aboutEveryone: 'Everyone',
    aboutLine: 'A record can hold an entry about someone else, such as a foetus, a donor or a relative.',
    leftOut: {
        one: '{count} data point of a type the builder does not read is not offered: {types}. Read it in AQL.',
        other: '{count} data points of types the builder does not read are not offered: {types}. Read them in AQL.',
    },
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

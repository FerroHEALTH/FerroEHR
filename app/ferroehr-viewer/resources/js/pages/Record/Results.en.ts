// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Results.tsx` in English. */
export const results = {
    tab: 'Results',
    title: 'Results',
    analytes: 'Analytes',
    latest: '{value} {units} · {when}',
    rangeLine: 'reference range {range}',
    count: { one: '{count} result', other: '{count} results' },
    range: '{low} to {high}',
    chart: 'Results over time',
    result: 'Result',
    normal: 'Reference range',
    upper: 'Upper reference limit',
    lower: 'Lower reference limit',
    summary: '{count} results of {name} from {first} to {last}, the last of them {value}.',
    undrawn: {
        time: {
            one: '{count} result is in the table only: its time is not complete.',
            other: '{count} results are in the table only: their time is not complete.',
        },
        unit: {
            one: '{count} result is in the table only: it is in another unit.',
            other: '{count} results are in the table only: they are in another unit.',
        },
        interval: {
            one: '{count} result is in the table only: it sums up an interval, such as a mean.',
            other: '{count} results are in the table only: they sum up an interval, such as a mean.',
        },
        number: {
            one: '{count} result is in the table only: it is no single number.',
            other: '{count} results are in the table only: they are no single number.',
        },
    },
    absent: 'Not recorded: {why}',
    inComposition: 'In the composition',
    caption: 'The results of {name}',
    collected: 'Collected',
    value: 'Value',
    flag: 'Flag',
    laboratory: 'Laboratory',
    high: 'High',
    low: 'Low',
    none: 'The CDR returned no laboratory result.',
    back: 'Back to the list',
    unnamed: 'Unnamed analyte',
    source: 'Read from openEHR-EHR-CLUSTER.laboratory_test_analyte.v1 in openEHR-EHR-OBSERVATION.laboratory_test_result.v1. A flag is the normal status the result carries, or its place against the normal range it carries.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    results: 'Results',
};

declare module '@/lang/compose' {
    interface PageMessages {
        results: typeof results;
    }
    interface PageNav {
        results: string;
    }
}

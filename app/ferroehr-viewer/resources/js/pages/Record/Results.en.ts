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
    summary: '{count} results of {name} from {first} to {last}, the latest {value} {units}.',
    undrawn: {
        one: '{count} result with a bound such as < 5, a sum over an interval such as a mean, another unit, no number or a time without its minutes is in the table only.',
        other: '{count} results with a bound such as < 5, a sum over an interval such as a mean, another unit, no number or a time without its minutes are in the table only.',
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Queries/Cohort.tsx` in English. */
export const cohort = {
    title: 'Cohort',
    line: 'Count the records that match criteria, without opening any of them. Each count is logged.',
    showAql: 'Show the AQL',
    hideAql: 'Hide the AQL',
    criteria: 'Criteria',
    add: 'Add a criterion',
    kinds: { problem: 'Problem', result: 'Result', age: 'Age' } as Record<string, string>,
    and: 'And',
    remove: 'Remove this criterion',
    code: 'SNOMED CT concept',
    subtypes: 'or a subtype',
    analyte: 'Analyte',
    above: 'Above',
    unit: 'Unit',
    days: 'In the last days',
    years: 'At least, in years',
    count: 'Count',
    save: 'Save as stored query',
    none: 'Add a criterion to count the records that match it.',
    matching: 'Matching records',
    of: 'of {total} EHRs',
    counted: 'counted {time}',
    notCounted: 'Not counted yet',
    fewerThan: 'fewer than {n}',
    small: 'Counts below 10 show as "fewer than 10".',
    withheld: 'withheld',
    withheldLine: 'The CDR withholds a count when too few records match.',
    leftOut:
        'Not in any count or in the total: records that are not queryable, are restricted or have an objection to research, and records you may not read.',
    certain:
        'A result with a bound counts only where it is certain: "< 150" does not count as above 100, and "> 100" does.',
    problem: 'Problem is {code}',
    problemSubtypes: 'Problem is {code} or a subtype',
    result: '{analyte} above {above} {unit} in the last {days} days',
    age: 'Age at least {years}',
    andStep: 'and {step}',
    aql: 'AQL',
    ageNotSaved: 'A cohort with an age is counted by the CDR and is not saved as AQL.',
    errors: {
        count: 'Add between one and eight criteria.',
        invalid: 'Fill this in.',
        decimal: 'Enter a number such as 7.5, with a decimal point and no commas.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    cohort: 'Cohort',
};

declare module '@/lang/compose' {
    interface PageMessages {
        cohort: typeof cohort;
    }
    interface PageNav {
        cohort: string;
    }
}

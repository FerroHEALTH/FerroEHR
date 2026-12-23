// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Problems.tsx` in English. */
export const problems = {
    tab: 'Problems',
    title: 'Problems',
    caption: 'The problems and diagnoses of this record',
    shown: 'Problems shown',
    problem: 'Problem or diagnosis',
    code: 'Code',
    onset: 'Onset',
    severity: 'Severity',
    recorder: 'Recorded by',
    status: 'Status',
    active: 'Active',
    resolved: 'Resolved',
    all: 'All',
    none: 'The CDR returned no problem or diagnosis.',
    noneShown: 'No problem in this list.',
    unnamed: 'Unnamed',
    source: 'Read from openEHR-EHR-EVALUATION.problem_diagnosis.v1 in every composition of this record. A problem with a date of resolution is resolved.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    problems: 'Problems',
};

declare module '@/lang/compose' {
    interface PageMessages {
        problems: typeof problems;
    }
    interface PageNav {
        problems: string;
    }
}

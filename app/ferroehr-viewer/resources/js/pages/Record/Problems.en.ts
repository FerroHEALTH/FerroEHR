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
    lists: { open: 'Open', history: 'In the history', ended: 'Ended', all: 'All' },
    lines: {
        open: 'No end is recorded, or the problem came back or is in remission. It is called active only where the record says so.',
        history: 'Past or inactive by its status, or in the history without an end date.',
        ended: 'Resolved, or refuted.',
    },
    standings: {
        active: 'Active',
        relapsed: 'Relapsed',
        remission: 'In remission',
        open: 'No end recorded',
        past: 'Past',
        inactive: 'Inactive',
        resolved: 'Resolved',
        refuted: 'Refuted',
    },
    ended: 'End or remission: {date}',
    none: 'The CDR returned no problem or diagnosis.',
    noneShown: 'No problem in this list.',
    unnamed: 'Unnamed',
    source: 'Read from openEHR-EHR-EVALUATION.problem_diagnosis.v1 in every composition of this record. A problem stands where its status says, also when it has an end date. Without a status it is past where its section is coded as the history of past illness (LOINC 11348-0).',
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

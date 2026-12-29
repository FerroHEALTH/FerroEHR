// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Retention/Index.tsx` in English. */
export const retention = {
    title: 'Retention',
    line: 'How long the CDR keeps each kind of record, and what is due for disposal.',
    rulesTitle: 'Rules',
    rulesLine: 'Periods in the register',
    rulesDescription: 'The retention register. The longest matching period wins.',
    dueTitle: 'Due for disposal',
    dueLine: 'EHRs past their period, no hold',
    dueDescription: 'Each period that has run, of EHRs without an EHR-wide hold, oldest first.',
    jurisdiction: 'Jurisdiction',
    appliesTo: 'Applies to',
    keeps: 'Keeps',
    countedFrom: 'Counted from',
    ground: 'Ground',
    patient: 'Patient',
    dueSince: 'Due since',
    objectsDue: 'Objects due',
    objectsHeld: 'Objects held',
    anchors: { last_commit: 'Last commit', death: 'Death', majority: 'Coming of age' },
    kinds: {
        EHR: 'Whole EHR',
        COMPOSITION: 'Compositions',
        EHR_STATUS: 'EHR status',
        FOLDER: 'Directory',
    } as Record<string, string>,
    noCard: 'No demographics',
    unlisted: 'Not in the patient list',
    unread: 'Patient not read',
    noRules: 'The register declares no period.',
    noneDue: 'Nothing is due for disposal.',
    records: { one: '{count} EHR', other: '{count} EHRs' },
    more: 'The first {count} are shown; more are due.',
    disposal:
        "The CDR disposes of nothing on a timer. Disposing of a due record is the controller's decision, carried out as a physical delete; the audit trail keeps that it happened.",
    addRule: 'Add a rule',
    addTitle: 'Add a retention rule',
    addLine:
        'A rule says how long a kind of record is kept. It replaces an earlier rule for the same kind, category and jurisdiction.',
    jurisdictionLine: 'Two capital letters, ISO 3166-1, such as NL.',
    category: 'Category',
    categoryLine:
        'An EHDS priority category, such as Medical-Imaging. Empty keys the rule on every object of the kind.',
    keepsYears: 'Keeps, in years',
    groundLine: 'The legal citation the period rests on.',
    add: 'Add rule',
    cancel: 'Cancel',
    ruleErrors: {
        jurisdiction: 'Give two capital letters.',
        category: '',
        years: 'Give a whole number of years from 1 to 200.',
        source: 'Give the legal citation, at most 500 characters.',
    },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    retention: 'Retention',
};

/** What the shell says once after a write of this page. */
export const notices = {
    retentionDeclared: 'The CDR added the retention rule.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        retention: typeof retention;
    }
    interface PageNav {
        retention: string;
    }
}

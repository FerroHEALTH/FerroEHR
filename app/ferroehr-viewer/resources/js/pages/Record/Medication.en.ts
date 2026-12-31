// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Medication.tsx` in English. */
export const medication = {
    tab: 'Medication',
    title: 'Medication',
    caption: 'The medication orders of this record',
    medication: 'Medication',
    directions: 'Dose and timing',
    noDirections: 'Not given as text',
    route: 'Route',
    period: 'Period',
    prescriber: 'Prescriber',
    status: 'Status',
    states: {
        active: 'Active',
        stopped: 'Stopped',
        expired: 'Expired',
        cancelled: 'Cancelled',
        aborted: 'Aborted',
        completed: 'Completed',
        postponed: 'Postponed',
        suspended: 'Suspended',
        unknown: 'State not known',
    },
    unnamedSteps: {
        one: '{count} step in this record ended or halted an order and does not say which.',
        other: '{count} steps in this record ended or halted an order and do not say which.',
    },
    between: '{start} to {stop}',
    from: 'From {start}',
    until: 'Until {stop}',
    none: 'The CDR returned no medication order.',
    unnamed: 'Unnamed',
    source: 'Read from versions 0 to 3 of openEHR-EHR-INSTRUCTION.medication_order, and from every action that ended or halted an order. A stopped order keeps its row.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    medication: 'Medication',
};

declare module '@/lang/compose' {
    interface PageMessages {
        medication: typeof medication;
    }
    interface PageNav {
        medication: string;
    }
}

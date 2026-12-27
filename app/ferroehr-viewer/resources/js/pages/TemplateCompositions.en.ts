// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/TemplateCompositions.tsx` in English. */
export const templateCompositions = {
    caption: 'The compositions committed against this template',
    search: 'Search by patient',
    patient: 'Patient',
    composition: 'Composition',
    start: 'Start time',
    composer: 'Composer',
    version: 'Version',
    period: 'Period',
    periods: { all: 'Any time', '7': 'Last 7 days', '30': 'Last 30 days', '365': 'Last 365 days' } as Record<
        string,
        string
    >,
    clear: 'Clear filter',
    open: 'Open composition',
    record: 'Open record',
    noCard: 'No demographics',
    notNamed: 'The CDR does not name this patient to you',
    unnamed: 'Unnamed',
    none: 'No composition uses this template yet.',
    noMatch: 'No composition matches these filters.',
    tooMany: 'The search finds more than 20 patients. Type more of the name, or a date of birth.',
    count: { one: '{count} composition', other: '{count} compositions' },
    today: '{count} today',
    note: 'This list is an AQL query run as you. Records you may not read are left out, and your view is logged.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        templateCompositions: typeof templateCompositions;
    }
}

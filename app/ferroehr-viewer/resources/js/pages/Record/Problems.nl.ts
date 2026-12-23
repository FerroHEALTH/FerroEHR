// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Problems.en';

/** The words of `pages/Record/Problems.tsx` in Dutch. */
export const problems: typeof en.problems = {
    tab: 'Problemen',
    title: 'Problemen',
    caption: 'De problemen en diagnoses van dit dossier',
    shown: 'Getoonde problemen',
    problem: 'Probleem of diagnose',
    code: 'Code',
    onset: 'Begin',
    severity: 'Ernst',
    recorder: 'Vastgelegd door',
    status: 'Status',
    active: 'Actief',
    resolved: 'Opgelost',
    all: 'Alle',
    none: 'Het CDR gaf geen probleem of diagnose terug.',
    noneShown: 'Geen probleem in deze lijst.',
    unnamed: 'Zonder naam',
    source: 'Gelezen uit openEHR-EHR-EVALUATION.problem_diagnosis.v1 in elke compositie van dit dossier. Een probleem met een datum van oplossing is opgelost.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    problems: 'Problemen',
};

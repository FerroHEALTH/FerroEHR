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
    lists: { open: 'Open', history: 'In de voorgeschiedenis', ended: 'Beëindigd', all: 'Alle' },
    lines: {
        open: 'Er is geen einde vastgelegd, of het probleem is teruggekomen of in remissie. Het heet alleen actief waar het dossier dat zegt.',
        history: 'Verleden of inactief volgens de status, of in de voorgeschiedenis zonder einddatum.',
        ended: 'Opgelost, of weerlegd.',
    },
    standings: {
        active: 'Actief',
        relapsed: 'Teruggekomen',
        remission: 'In remissie',
        open: 'Geen einde vastgelegd',
        past: 'Verleden',
        inactive: 'Inactief',
        resolved: 'Opgelost',
        refuted: 'Weerlegd',
    },
    ended: 'Einde of remissie: {date}',
    none: 'Het CDR gaf geen probleem of diagnose terug.',
    noneShown: 'Geen probleem in deze lijst.',
    unnamed: 'Zonder naam',
    source: 'Gelezen uit openEHR-EHR-EVALUATION.problem_diagnosis.v1 in elke compositie van dit dossier. Een probleem staat waar zijn status zegt, ook met een einddatum. Zonder status is het verleden waar zijn sectie gecodeerd is als voorgeschiedenis (LOINC 11348-0).',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    problems: 'Problemen',
};

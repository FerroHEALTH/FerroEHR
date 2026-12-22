// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Summary.tsx` in English. */
export const summary = {
    tab: 'Summary',
    recent: 'Recent compositions',
    all: 'All {count}',
    allLabel: 'All {count} compositions of this record',
    composition: 'Composition',
    composer: 'Composer',
    time: 'Time',
    noCompositions: 'This record holds no composition yet.',
    problems: 'Problems',
    noProblems: 'No problem or diagnosis recorded.',
    medication: 'Medication',
    noMedication: 'No medication order recorded.',
    allergies: 'Allergies and intolerances',
    noAllergies: 'No allergy or intolerance recorded.',
    unnamed: 'Unnamed',
    unnamedRecord: 'Record',
    since: 'Since {date}',
    allProblems: 'All {count} problems of this record',
    allMedication: 'All {count} medication orders of this record',
    problemsLine: '{active} active, {resolved} resolved',
    medicationLine: '{active} active',
    vitals: 'Vital signs',
    trends: 'Trends',
    noVitals: 'No vital signs recorded.',
    news2: 'NEWS2 score {score}',
    bloodPressure: 'Blood pressure',
    pulse: 'Pulse',
    temperature: 'Temperature',
    respiration: 'Respiration',
    spo2: 'SpO₂',
    consciousness: 'Consciousness',
    high: 'High',
    low: 'Low',
};

declare module '@/lang/compose' {
    interface PageMessages {
        summary: typeof summary;
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Summary.tsx` in English. */
export const summary = {
    tab: 'Summary',
    overFinished: {
        one: '{count} draft replaces a finished version in the lists.',
        other: '{count} drafts replace a finished version in the lists.',
    },
    finishedVersion: 'Finished version',
    finishedNumber: 'Finished version {number}',
    moreDrafts: 'The record holds more drafts than were read.',
    recent: 'Recent compositions',
    all: 'All {count}',
    allPlain: 'All',
    allLabel: 'All {count} compositions of this record',
    allOpen: 'All compositions of this record',
    composition: 'Composition',
    composer: 'Composer',
    time: 'Time',
    noCompositions: 'The CDR returned no composition.',
    problems: 'Problems',
    noProblems: 'The CDR returned no problem or diagnosis.',
    noOpenProblems: 'No open problem.',
    medication: 'Medication',
    noMedication: 'The CDR returned no medication order.',
    noActiveMedication: 'No active medication order.',
    allergies: 'Allergies and intolerances',
    noAllergies: 'The CDR returned no allergy or intolerance.',
    noActiveAllergies: 'The CDR returned no active allergy or intolerance.',
    nothingStated:
        'The CDR returned no allergy, and no statement that the patient has none. The patient can still have one.',
    stated: 'Stated in the record',
    statedUnread: 'What the record states about allergies could not be read.',
    statedCut: 'Only the newest {count} statements were read. The record holds more.',
    unavailable: 'Stated as not available',
    wordless: 'A statement without words',
    allStated: 'Show all {count}',
    fewerStated: 'Show fewer',
    unnamed: 'Unnamed',
    unnamedRecord: 'Record',
    since: 'Since {date}',
    allProblems: 'All {count} problems of this record',
    allMedication: 'All {count} medication orders of this record',
    problemLists: { open: '{count} open', history: '{count} in the history', ended: '{count} ended' },
    certainties: {
        unconfirmed: 'Not confirmed',
        suspected: 'Suspected',
        likely: 'Likely',
    },
    pastAllergy: { resolved: 'No longer active: {substance}', refuted: 'Ruled out: {substance}' },
    medicationLine: '{active} active',
    others: {
        one: '{count} entry is about another person than the patient.',
        other: '{count} entries are about another person than the patient.',
    },
    vitals: 'Vital signs',
    trends: 'Trends',
    noVitals: 'The CDR returned no vital signs.',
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

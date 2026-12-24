// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Summary.en';

/** The words of `pages/Record/Summary.tsx` in Dutch. */
export const summary: typeof en.summary = {
    tab: 'Samenvatting',
    recent: 'Recente composities',
    all: 'Alle {count}',
    allPlain: 'Alle',
    allLabel: 'Alle {count} composities van dit dossier',
    allOpen: 'Alle composities van dit dossier',
    composition: 'Compositie',
    composer: 'Auteur',
    time: 'Tijd',
    noCompositions: 'Het CDR gaf geen compositie terug.',
    problems: 'Problemen',
    noProblems: 'Het CDR gaf geen probleem of diagnose terug.',
    noActiveProblems: 'Geen actief probleem.',
    medication: 'Medicatie',
    noMedication: 'Het CDR gaf geen medicatieopdracht terug.',
    noActiveMedication: 'Geen actieve medicatieopdracht.',
    allergies: 'Allergieën en intoleranties',
    noAllergies: 'Het CDR gaf geen allergie of intolerantie terug.',
    unnamed: 'Zonder naam',
    unnamedRecord: 'Dossier',
    since: 'Sinds {date}',
    allProblems: 'Alle {count} problemen van dit dossier',
    allMedication: 'Alle {count} medicatieopdrachten van dit dossier',
    problemsLine: '{active} actief, {resolved} opgelost',
    medicationLine: '{active} actief',
    others: {
        one: '{count} vermelding gaat over een ander dan de patiënt.',
        other: '{count} vermeldingen gaan over een ander dan de patiënt.',
    },
    vitals: 'Vitale functies',
    trends: 'Trends',
    noVitals: 'Het CDR gaf geen vitale functies terug.',
    news2: 'NEWS2-score {score}',
    bloodPressure: 'Bloeddruk',
    pulse: 'Pols',
    temperature: 'Temperatuur',
    respiration: 'Ademhaling',
    spo2: 'SpO₂',
    consciousness: 'Bewustzijn',
    high: 'Hoog',
    low: 'Laag',
};

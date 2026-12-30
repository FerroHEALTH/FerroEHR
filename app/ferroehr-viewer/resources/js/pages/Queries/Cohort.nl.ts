// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Cohort.en';

/** The words of `pages/Queries/Cohort.tsx` in Dutch. */
export const cohort: typeof en.cohort = {
    title: 'Cohort',
    line: 'Tel de dossiers die aan criteria voldoen, zonder er een te openen. Elke telling wordt vastgelegd.',
    showAql: 'De AQL tonen',
    hideAql: 'De AQL verbergen',
    criteria: 'Criteria',
    add: 'Criterium toevoegen',
    kinds: { problem: 'Probleem', result: 'Uitslag', age: 'Leeftijd' } as Record<string, string>,
    and: 'En',
    remove: 'Dit criterium verwijderen',
    code: 'SNOMED CT-concept',
    subtypes: 'of een subtype',
    analyte: 'Analyt',
    above: 'Boven',
    unit: 'Eenheid',
    days: 'In de laatste dagen',
    years: 'Minstens, in jaren',
    count: 'Tellen',
    save: 'Opslaan als opgeslagen query',
    none: 'Voeg een criterium toe om de dossiers te tellen die eraan voldoen.',
    matching: 'Dossiers die voldoen',
    of: 'van {total} EPD’s',
    counted: 'geteld om {time}',
    notCounted: 'Nog niet geteld',
    fewerThan: 'minder dan {n}',
    small: 'Aantallen onder de 10 staan er als "minder dan 10".',
    withheld: 'achtergehouden',
    withheldLine: 'Het CDR houdt een aantal achter als er te weinig dossiers voldoen.',
    leftOut:
        'In geen aantal en niet in het totaal: dossiers die niet doorzoekbaar zijn, beperkt zijn of een bezwaar tegen onderzoek hebben, en dossiers die u niet mag lezen.',
    certain:
        'Een uitslag met een grens telt alleen mee als het zeker is: "< 150" telt niet als boven 100, en "> 100" wel.',
    problem: 'Probleem is {code}',
    problemSubtypes: 'Probleem is {code} of een subtype',
    result: '{analyte} boven {above} {unit} in de laatste {days} dagen',
    age: 'Leeftijd minstens {years}',
    andStep: 'en {step}',
    aql: 'AQL',
    ageNotSaved: 'Een cohort met een leeftijd telt het CDR zelf en wordt niet als AQL opgeslagen.',
    errors: {
        count: 'Voeg tussen een en acht criteria toe.',
        invalid: 'Vul dit in.',
        decimal: 'Vul een getal in zoals 7,5, met een decimale komma en zonder punten.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    cohort: 'Cohort',
};

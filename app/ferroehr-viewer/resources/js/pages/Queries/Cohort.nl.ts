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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Build.en';

/** The words of `pages/Queries/Build.tsx` in Dutch. */
export const build: typeof en.build = {
    title: 'Bouwen',
    line: 'Bouw AQL vanuit een template. De getoonde AQL is wat Uitvoeren verstuurt.',
    template: 'Template',
    pickTemplate: 'Kies een template',
    templateLine: 'Operationeel template, ADL 1.4',
    noTemplates: 'Het CDR heeft geen template.',
    returns: 'Geeft terug',
    shapes: {
        points: 'Datapunten',
        compositions: 'Composities',
        count: 'Een aantal',
        ehrs: 'EPD’s',
    } as Record<string, string>,
    shapeLines: {
        points: 'Eén rij per waarde',
        compositions: 'Eén rij per document en passende entry',
        count: 'Hoeveel documenten voldoen',
        ehrs: 'Een cohort van dossiers',
    } as Record<string, string>,
    points: 'Datapunten',
    addPoint: 'Datapunt toevoegen',
    removePoint: '{label} verwijderen',
    noPoints: 'Voeg de datapunten toe die de query leest.',
    conditions: 'Voorwaarden',
    matchOf: 'Voldoe aan, {legend}',
    matchAll: 'alle',
    matchAny: 'een',
    addCondition: 'Voorwaarde toevoegen',
    addGroup: 'Groep toevoegen',
    group: 'Groep {number}',
    openAql: 'Openen in AQL',
    removeCondition: 'De voorwaarde op {label} verwijderen',
    point: 'Datapunt',
    category: 'Categorie',
    document: 'het document zelf',
    operator: 'Vergelijking',
    value: 'Waarde',
    unit: 'Eenheid',
    valueHint: 'Vul een getal in voor een hoeveelheid, zoals 140. Elke waarde gaat als parameter mee.',
    boundHint:
        'Een waarde met een grens telt mee zodra ze aan de voorwaarde kan voldoen: "> 300" telt mee voor "minstens 350" en voor "hoogstens 350", want ze kan beide zijn. Zet de waarde als gegeven in de lijst om haar grens te zien. Een waarde bij benadering, zoals "~ 300", telt op haar getal.',
    lacks: {
        value: 'Vul een waarde in of verwijder de voorwaarde. De query draait niet zonder.',
        number: 'Vul een getal in zoals 7.5, met een decimale punt.',
        unit: 'Geef de eenheid. Het template staat er meer dan een toe, en getallen in twee eenheden zijn niet te vergelijken.',
    } as Record<string, string>,
    unfinished: 'Een voorwaarde is nog niet compleet, dus de query draait nog niet.',
    about: 'Entries over',
    aboutPatient: 'De patiënt',
    aboutEveryone: 'Iedereen',
    aboutLine: 'Een dossier kan een entry over iemand anders bevatten, zoals een foetus, een donor of een familielid.',
    leftOut: {
        one: '{count} datapunt van een type dat de bouwer niet leest staat er niet bij: {types}. Lees het in AQL.',
        other: '{count} datapunten van types die de bouwer niet leest staan er niet bij: {types}. Lees ze in AQL.',
    },
    order: 'Sorteren op tijd',
    orders: { newest: 'Nieuwste eerst', oldest: 'Oudste eerst', none: 'Geen volgorde' } as Record<string, string>,
    limit: 'Limiet',
    aql: 'AQL',
    copy: 'Kopiëren',
    copied: 'De AQL is gekopieerd.',
    notRun: 'Kies een template en voer de query uit om de rijen te zien.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    build: 'Bouwen',
};

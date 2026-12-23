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
        compositions: 'Eén rij per document',
        count: 'Hoeveel er voldoen',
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
    operator: 'Vergelijking',
    value: 'Waarde',
    unit: 'Eenheid',
    valueHint: 'Vul een getal in voor een hoeveelheid, zoals 140. Elke waarde gaat als parameter mee.',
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

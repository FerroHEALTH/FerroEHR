// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Results.en';

/** The words of `pages/Record/Results.tsx` in Dutch. */
export const results: typeof en.results = {
    tab: 'Uitslagen',
    title: 'Uitslagen',
    analytes: 'Bepalingen',
    latest: '{value} {units} · {when}',
    rangeLine: 'referentiebereik {range}',
    count: { one: '{count} uitslag', other: '{count} uitslagen' },
    range: '{low} tot {high}',
    chart: 'Uitslagen in de tijd',
    result: 'Uitslag',
    normal: 'Referentiebereik',
    upper: 'Bovengrens referentiebereik',
    lower: 'Ondergrens referentiebereik',
    summary: '{count} uitslagen van {name} van {first} tot {last}, de laatste {value} {units}.',
    undrawn: {
        one: '{count} uitslag met een grens zoals < 5, een waarde over een interval zoals een gemiddelde, een andere eenheid, geen getal of een tijd zonder minuten staat alleen in de tabel.',
        other: '{count} uitslagen met een grens zoals < 5, een waarde over een interval zoals een gemiddelde, een andere eenheid, geen getal of een tijd zonder minuten staan alleen in de tabel.',
    },
    absent: 'Niet vastgelegd: {why}',
    inComposition: 'In de compositie',
    caption: 'De uitslagen van {name}',
    collected: 'Afgenomen',
    value: 'Waarde',
    flag: 'Markering',
    laboratory: 'Laboratorium',
    high: 'Hoog',
    low: 'Laag',
    none: 'Het CDR gaf geen laboratoriumuitslag terug.',
    unnamed: 'Naamloze bepaling',
    source: 'Gelezen uit openEHR-EHR-CLUSTER.laboratory_test_analyte.v1 in openEHR-EHR-OBSERVATION.laboratory_test_result.v1. Een markering is de normaalstatus die de uitslag meedraagt, of de plaats ten opzichte van het normaalbereik dat ze meedraagt.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    results: 'Uitslagen',
};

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
    summary: '{count} uitslagen van {name} van {first} tot {last}, de laatste daarvan {value}.',
    undrawn: {
        time: {
            one: '{count} uitslag staat alleen in de tabel: de tijd is niet volledig.',
            other: '{count} uitslagen staan alleen in de tabel: hun tijd is niet volledig.',
        },
        unit: {
            one: '{count} uitslag staat alleen in de tabel: die heeft een andere eenheid.',
            other: '{count} uitslagen staan alleen in de tabel: ze hebben een andere eenheid.',
        },
        interval: {
            one: '{count} uitslag staat alleen in de tabel: die vat een interval samen, zoals een gemiddelde.',
            other: '{count} uitslagen staan alleen in de tabel: ze vatten een interval samen, zoals een gemiddelde.',
        },
        number: {
            one: '{count} uitslag staat alleen in de tabel: die is niet één getal.',
            other: '{count} uitslagen staan alleen in de tabel: ze zijn niet één getal.',
        },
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
    back: 'Terug naar de lijst',
    unnamed: 'Naamloze bepaling',
    source: 'Gelezen uit openEHR-EHR-CLUSTER.laboratory_test_analyte.v1 in openEHR-EHR-OBSERVATION.laboratory_test_result.v1. Een markering is de normaalstatus die de uitslag meedraagt, of de plaats ten opzichte van het normaalbereik dat ze meedraagt.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    results: 'Uitslagen',
};

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Composition.en';

/** The words of `pages/Record/Composition.tsx` in Dutch. */
export const composition: typeof en.composition = {
    nearby: 'Composities van dit dossier',
    reading: 'Lezen',
    document: 'Document',
    views: 'Weergaven van deze compositie',
    templateLine: 'Template {template}',
    versionOf: 'Versie {number} van {latest}',
    versions: 'Versies',
    setting: 'Zorgsetting',
    facility: 'Instelling',
    composer: 'Auteur',
    language: 'Taal',
    start: 'Begintijd',
    sources: 'Template en archetypes',
    format: 'Formaat',
    documentLabel: 'De compositie als {format}',
    loading: 'De compositie wordt uit het CDR gelezen…',
    deleted: 'Deze versie legt het verwijderen van de compositie vast en heeft dus geen inhoud.',
    empty: 'Deze entry legt geen waarde vast.',
    unnamed: 'Zonder naam',
    edit: 'Bewerken als nieuwe versie',
};

/** The words of a recorded value and of what the record says about it (`lib/rm.ts`), in Dutch. */
export const values: typeof en.values = {
    yes: 'Ja',
    no: 'Nee',
    normal: {
        HHH: 'Kritiek hoog',
        HH: 'Afwijkend hoog',
        H: 'Net te hoog',
        N: 'Normaal',
        L: 'Net te laag',
        LL: 'Afwijkend laag',
        LLL: 'Kritiek laag',
    },
    normalRange: 'Normaal: {range}',
    matches: {
        '=': 'Gelijk aan {code}',
        '>': 'Ruimere term {code}',
        '<': 'Engere term {code}',
        '?': 'Verwante term {code}',
    },
    language: 'Geschreven in {code}',
    link: 'Link {uri}',
    type: 'Soort {value}',
    issuer: 'Uitgegeven door {value}',
    assigner: 'Toegekend door {value}',
    bytes: '{value} bytes',
    formalism: 'Geschreven als {value}',
    terminal: 'Eindtoestand',
    absent: 'Niet vastgelegd: {why}',
};

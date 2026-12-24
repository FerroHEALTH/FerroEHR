// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Aql.en';

/** The words of `pages/Queries/Aql.tsx` in Dutch. */
export const query: typeof en.query = {
    title: 'AQL',
    line: 'Schrijf AQL en voer het uit op het CDR. Elke uitvoering wordt vastgelegd.',
    save: 'Opslaan in het CDR',
    run: 'Uitvoeren',
    file: 'query.aql',
    editor: 'AQL',
    openInBuild: 'Openen in Bouwen',
    notBuilt: 'Bouwen opent alleen AQL die het zelf schreef.',
    changedByHand: 'De AQL is aangepast, dus Bouwen heeft er geen formulier meer voor.',
    placeholder: 'SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c',
    valid: 'Geldige AQL 1.1.',
    empty: 'Schrijf een query om die te controleren.',
    checking: 'Controleren…',
    parametersNamed: { one: 'Eén parameter: {names}.', other: '{count} parameters: {names}.' },
    problems: { one: '{count} probleem', other: '{count} problemen' },
    at: 'Regel {line}, kolom {column}',
    faults: {
        token: '{found} is geen AQL.',
        unexpected: '{found} wordt hier niet verwacht.',
        ended: 'De query houdt te vroeg op.',
        tooDeep: 'De query is dieper genest dan het CDR aanneemt.',
    } as Record<string, string>,
    parameters: 'Parameters',
    noParameters: 'Deze query heeft geen parameters.',
    parameter: 'Waarde van ${name}',
    bindHint:
        'Waarden worden bij het uitvoeren gebonden. Zet een getal tussen aanhalingstekens om het als tekst te sturen.',
    results: 'Resultaten',
    ranMeta: '{rows} · pagina {page}',
    exports: { csv: 'CSV exporteren', json: 'JSON exporteren' },
    exportTooLarge:
        'Een export bevat alle rijen of geen. Selecteert de query er te veel, verfijn hem dan of geef hem een LIMIT.',
    rows: { one: '{count} rij', other: '{count} rijen' },
    ownWindow: 'de query heeft een eigen LIMIT',
    noRows: 'De query gaf geen rijen.',
    noValue: 'geen waarde',
    changed:
        'Deze rijen horen bij de query zoals u die het laatst uitvoerde. U hebt die daarna gewijzigd. Voer hem uit om de eigen rijen te zien.',
    unordered: 'De query heeft geen ORDER BY, dus een pagina kan rijen van een andere pagina herhalen of rijen missen.',
    notRun: 'Voer de query uit om de rijen te zien.',
    previous: 'Vorige pagina',
    next: 'Volgende pagina',
    view: 'Weergave van de resultaten',
    table: 'Tabel',
    chart: 'Grafiek',
    chartSummary: '{rows} rijen over {x}.',
    chartBounded: {
        one: '{count} waarde met een grens zoals < 5, of van een interval zoals een gemiddelde, staat alleen in de tabel.',
        other: '{count} waarden met een grens zoals < 5, of van een interval zoals een gemiddelde, staan alleen in de tabel.',
    },
    chartUnplaced: {
        one: '{count} rij met alleen een datum of een uur staat alleen in de tabel.',
        other: '{count} rijen met alleen een datum of een uur staan alleen in de tabel.',
    },
    noCard: 'Geen demografie',
    saveTitle: 'Opslaan in het CDR als opgeslagen query',
    saveLine: 'Een opgeslagen naam en versie veranderen nooit; sla een nieuwe versie op om iets te wijzigen.',
    namespace: 'Namespace',
    name: 'Naam',
    version: 'Versie',
    savesAs: 'Wordt opgeslagen als {qualified} {version}',
    cancel: 'Annuleren',
    saveConfirm: 'Query opslaan',
    errors: {
        required: 'Schrijf eerst een query.',
        long: 'De query is te lang.',
        grammar: 'Gebruik de letters a tot z, cijfers, punt, streepje en liggend streepje.',
        reserved: 'De naam aql is gereserveerd.',
        name: 'Geef de query een naam.',
        version: 'Geef de versie als major.minor.patch, zoals 1.0.0.',
        taken: 'Het CDR heeft deze versie al. Sla een hogere op.',
        refused: 'Het CDR weigerde deze AQL.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    aql: 'AQL',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    querySaved: 'Het CDR heeft de opgeslagen query opgeslagen.',
};

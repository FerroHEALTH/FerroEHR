// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Stored.en';

/** The words of `pages/Queries/Stored.tsx` in Dutch. */
export const stored: typeof en.stored = {
    title: 'Opgeslagen queries',
    line: 'Elke opgeslagen query van het CDR. Een opgeslagen naam en versie veranderen nooit.',
    caption: 'De opgeslagen queries van het CDR, per namespace en naam',
    filter: 'Queries filteren',
    clear: 'Filter wissen',
    namespace: 'Namespace',
    noNamespace: 'Geen namespace',
    name: 'Naam',
    version: 'Versie',
    versions: 'Versies',
    parameters: 'Parameters',
    saved: 'Opgeslagen',
    run: 'Uitvoeren',
    newQuery: 'Nieuwe query',
    openInQuery: 'Openen in Query',
    copyName: 'Gekwalificeerde naam kopiëren',
    copied: 'De gekwalificeerde naam staat op het klembord.',
    deleteVersion: 'Deze versie verwijderen…',
    none: 'Het CDR heeft nog geen opgeslagen query.',
    noMatch: 'Geen opgeslagen query past bij dit filter.',
    count: '{queries} in {namespaces}',
    queries: { one: '{count} opgeslagen query', other: '{count} opgeslagen queries' },
    namespaces: { one: '{count} namespace', other: '{count} namespaces' },
    views: 'Weergaven van deze opgeslagen query',
    definition: 'Definitie',
    facts: '{qualified} · {versions} · opgeslagen {saved}',
    versionCount: { one: '{count} versie', other: '{count} versies' },
    aqlOf: 'AQL, versie {version}',
    copy: 'Kopiëren',
    noParameters: 'Deze query heeft geen parameters.',
    about: 'Over',
    qualified: 'Gekwalificeerde naam',
    type: 'Type',
    whichVersion: 'Welke versie wordt uitgevoerd',
    latest: 'Laatste versie',
    latestLine: 'Geen versie meegestuurd',
    prefix: 'Versieprefix',
    prefixLine: 'Laatste die past',
    exact: 'Exacte versie',
    exactLine: 'Alleen deze',
    prefixHint: '1 of 1.1',
    exactHint: '1.1.0',
    whichFirst: 'Typ een versie om de AQL ervan te zien.',
    parameter: 'Waarde van ${name}',
    aql: 'AQL',
    notRun: 'Voer de query uit om de rijen te zien.',
    request: 'Verzoek',
    logged: 'Het CDR legt elke uitvoering vast.',
    isLatest: '{version} (laatste)',
    compare: 'Vergelijken',
    compareFrom: 'Oudere versie',
    compareTo: 'Nieuwere versie',
    same: 'De twee versies hebben dezelfde AQL.',
    deleteA: 'Een versie verwijderen…',
    deleteTitle: '{qualified} {version} verwijderen?',
    deleteLine: 'Clients die deze versie aanroepen krijgen voortaan 404. Dit kan niet ongedaan worden gemaakt.',
    deleteLast:
        'Clients die deze versie aanroepen krijgen voortaan 404, en er blijft geen versie van de query over. Dit kan niet ongedaan worden gemaakt.',
    deleteKept: 'Versie {version} blijft bestaan.',
    deleteType: 'Typ de versie ter bevestiging:',
    deleteConfirm: 'Versie verwijderen',
    deleteWhich: 'Te verwijderen versie',
    errors: {
        prefix: 'Een prefix is een hoofdnummer, of een hoofd- en subnummer, zoals 1 of 1.1.',
        exact: 'Een exacte versie is major.minor.patch, zoals 1.1.0.',
        none: 'Het CDR heeft geen versie van deze query die daarbij past.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    query: 'Query',
    storedQueries: 'Opgeslagen queries',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    queryVersionDeleted: 'Het CDR heeft de versie van de opgeslagen query verwijderd.',
};

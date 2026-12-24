// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './AccessLog.en';

/** The words of `pages/Record/AccessLog.tsx` in Dutch. */
export const accessLog: typeof en.accessLog = {
    tab: 'Toegangslog',
    title: 'Toegangslog',
    line: 'Wie dit dossier heeft geraadpleegd, zoals FerroEHR het vastlegde. Dat u dit log leest, wordt ook vastgelegd.',
    caption: 'De toegangen van de laatste 30 dagen, nieuwste eerst',
    recorded: 'Vastgelegd',
    accessor: 'Wie',
    action: 'Actie',
    reached: 'Bereikt',
    outcome: 'Uitkomst',
    open: 'Openen',
    openEntry: 'Open de vermelding van {date}',
    ground: 'Grond',
    exceptional: 'Gerechtvaardigd of noodtoegang',
    own: 'Ook de eigen inzage van de persoon',
    clear: 'Filters wissen',
    export: 'Het hele logboek exporteren',
    none: 'Geen toegang in de laatste 30 dagen.',
    count: { one: '{count} toegang, laatste 30 dagen', other: '{count} toegangen, laatste 30 dagen' },
    capped: 'De nieuwste {count} toegangen van de laatste 30 dagen staan in de lijst.',
    removed: 'Verwijderd {date}, de bewaartermijn liep af',
    tombstone: 'Vermelding verwijderd',
    person: 'De persoon',
    unbound: 'Login {login}',
    bound: 'Een gekoppelde partij',
    whole: 'Heel dossier',
    withheld: 'achtergehouden',
    more: { one: 'nog {count}', other: 'nog {count}' },
    grounds: { justification: 'Gerechtvaardigd', emergency: 'Noodtoegang' },
    actions: {
        R: 'lezen',
        query: 'zoekvraag',
        C: 'aanmaken',
        U: 'wijzigen',
        D: 'verwijderen',
        export: 'export',
        import: 'import',
    } as Record<string, string>,
    outcomes: {
        granted: 'Toegestaan',
        'partially granted': 'Deels toegestaan',
        refused: 'Geweigerd',
        failed: 'Mislukt',
    } as Record<string, string>,
    kinds: {
        person: 'Persoon',
        'delegated person': 'Persoon via een applicatie',
        datasubject: 'De persoon',
        representative: 'Vertegenwoordiger',
        'external person': 'Persoon van een andere organisatie',
        organisation: 'Organisatie',
        system: 'Systeem',
    } as Record<string, string>,
    types: {
        COMPOSITION: 'Compositie',
        EHR_STATUS: 'EHR-status',
        EHR_ACCESS: 'Toegangsinstellingen',
        FOLDER: 'Mappen',
        EHR: 'EHR',
        ACCESS_LOG_RECORD: 'Toegangslog',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    accessLog: 'Toegangslog',
};

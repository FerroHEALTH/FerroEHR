// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { compose, type PageFile } from './compose';
import type { Messages, ShellWords } from './en';

/** The words of the shell and the shared components in Dutch. */
const shell: ShellWords = {
    product: 'FerroEHR Viewer',
    provider: 'FerroSMART',
    signInHint: 'Het klinische dossiersysteem van uw organisatie. Toegang wordt vastgelegd.',
    signedOutLine: 'Uw sessie is beëindigd en deze browser bewaart geen van haar pagina’s.',
    expiredLine: 'U was te lang inactief, dus de sessie is beëindigd.',
    via: {
        provider: 'Aangemeld via FerroSMART',
        account: 'CDR-account',
    },
    account: {
        account: 'Het CDR accepteerde deze gebruikersnaam en dit wachtwoord niet.',
        unavailable: 'Het CDR kon het account niet controleren. Probeer het zo opnieuw.',
        username: 'Vul de gebruikersnaam van uw CDR-account in.',
        password: 'Vul het wachtwoord van uw CDR-account in.',
    } as Record<string, string>,
    nav: {
        accessPolicy: 'Toegangsbeleid',
        console: 'Console',
        overview: 'Overzicht',
        queries: 'Queries',
        record: 'Dossier',
        records: 'Dossiers',
    },
    status: {
        up: 'CDR bereikbaar',
        down: 'CDR antwoordt niet',
    },
    foot: {
        line: 'FerroEHR Viewer {version}, gemaakt door {manufacturer}',
        about: 'Over',
    },
    sandbox: {
        title: 'Sandbox:',
        open: { one: '{count} productiewaarborg staat open.', other: '{count} productiewaarborgen staan open.' },
        rule: 'Deze omgeving mag geen echte patiëntgegevens bevatten.',
        review: 'Bekijken',
    },
    notices: {
        ehrDeleted: 'Het CDR heeft het EHR verwijderd.',
        pageExpired: 'De pagina is verlopen. Probeer het opnieuw.',
    } as Record<string, string>,
    shortcuts: {
        general: 'Algemeen',
        search: 'Zoeken',
        list: 'Sneltoetsen',
        sidebar: 'De zijbalk tonen of verbergen',
        close: 'Een venster of menu sluiten',
        dashboard: 'Overzicht',
        help: 'Help',
    },
    failure: {
        forbidden: 'Het CDR weigerde uw account voor deze lezing.',
        refused: 'Het CDR weigerde deze lezing.',
        unreachable: 'Het CDR was niet bereikbaar.',
        unreadable: 'Het CDR antwoordde iets wat de viewer niet kan lezen.',
        status: 'Status {status}',
        forbiddenWrite: 'Het CDR weigerde uw account voor deze wijziging.',
        refusedWrite: 'Het CDR weigerde deze wijziging.',
        unreachableWrite: 'Het CDR was niet bereikbaar, dus er is niets gewijzigd.',
        unreadableWrite: 'Het CDR gaf een antwoord dat de viewer niet kan lezen.',
    } as Record<string, string>,
    record: {
        views: 'Weergaven van dit dossier',
        noCard: 'Geen persoonsgegevens',
        born: 'geboren {date}',
        bornAged: 'geboren {date} ({age})',
        subject: 'Persoon',
        subjectLabel: 'het persoonsnummer van EHR {ehr}',
        revealRefused: 'Het CDR toonde het persoonsnummer niet.',
        ehr: 'EHR',
        queryable: 'Doorzoekbaar',
        notQueryable: 'Niet doorzoekbaar',
        modifiable: 'Wijzigbaar',
        notModifiable: 'Niet wijzigbaar',
        logged: 'Uw inzage wordt vastgelegd',
        copyEhrId: 'EHR-id kopiëren',
        copied: 'Het EHR-id staat op het klembord.',
        delete: 'EHR verwijderen…',
        launch: 'Openen in {app}',
        launchFailed: 'De app kon niet worden gestart',
        launchUnknown: 'Deze app wordt hier niet aangeboden.',
        deleteTitle: 'Dit EHR verwijderen?',
        deleteLine: 'Dit verwijdert het EHR en alle {count} composities, hun versies en de directory, voorgoed.',
        deleteConfirm: 'EHR verwijderen',
        deleteType: 'Typ de eerste 8 tekens van het EHR-id:',
        deleteRole: 'Vraagt de admin-API en de ADMIN-rol van het CDR. De verwijdering staat in het auditspoor.',
    },
    hold: {
        title: 'Een compositie achterhouden voor de persoon',
        line: 'EHDS art. 3, lid 3. De persoon ziet de compositie zodra u haar vrijgeeft of de termijn afloopt.',
        confirm: 'Compositie achterhouden',
        composition: 'Compositie',
        compositionError: 'Kies de compositie die u wilt achterhouden.',
        basis: 'Grond',
        basisError: 'Geef in hoogstens 500 tekens aan waarom de compositie wordt achtergehouden.',
        until: 'Tot en met',
        untilLine: 'De laatste dag van de termijn. Leeg houdt haar achter zo lang als het CDR toestaat.',
        untilError: 'Deze dag heeft geen begin in de tijdzone van de site.',
    },
    composeForm: {
        required: 'Verplicht',
        none: 'Geen',
        yes: 'Ja',
        no: 'Nee',
        between: '{min} tot {max}',
        atLeast: 'Ten minste {min}',
        unitOf: 'Eenheid van {field}',
        atMost: 'Ten hoogste {max}',
        valueErrors: {
            decimal: 'Vul een getal in.',
            integer: 'Vul een geheel getal in.',
            boolean: 'Kies ja of nee.',
            choice: 'Kies een waarde uit de lijst.',
        } as Record<string, string>,
    },
};

/** Every word of the viewer in Dutch, each page's from its own `<Page>.nl.ts`. */
export const nl: Messages = compose(shell, import.meta.glob<PageFile>('../pages/**/*.nl.ts', { eager: true }));

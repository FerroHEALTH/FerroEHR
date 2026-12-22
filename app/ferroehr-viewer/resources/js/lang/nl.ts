// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { grants } from '@/pages/Access/Grants.nl';
import { registers } from '@/pages/Access/Registers.nl';
import { role } from '@/pages/Access/Role.nl';
import { audit } from '@/pages/Audit/Trail.nl';
import { dashboard } from '@/pages/Dashboard.nl';
import { error } from '@/pages/Error.nl';
import { help } from '@/pages/Help.nl';
import { parties } from '@/pages/Parties.nl';
import { party } from '@/pages/Party.nl';
import { partyForm } from '@/pages/PartyForm.nl';
import { patients } from '@/pages/Patients.nl';
import { importExtract } from '@/pages/Patients/ImportExtract.nl';
import { newEhr } from '@/pages/Patients/NewEhr.nl';
import { preferences } from '@/pages/Preferences.nl';
import { query } from '@/pages/Queries/Aql.nl';
import { build } from '@/pages/Queries/Build.nl';
import { cohort } from '@/pages/Queries/Cohort.nl';
import { stored } from '@/pages/Queries/Stored.nl';
import { access } from '@/pages/Record/Access.nl';
import { accessLog } from '@/pages/Record/AccessLog.nl';
import { accessLogEntry } from '@/pages/Record/AccessLogEntry.nl';
import { care } from '@/pages/Record/Care.nl';
import { composition } from '@/pages/Record/Composition.nl';
import { compositionEdit } from '@/pages/Record/CompositionEdit.nl';
import { compositions } from '@/pages/Record/Compositions.nl';
import { contributions } from '@/pages/Record/Contributions.nl';
import { legalMarks } from '@/pages/Record/LegalMarks.nl';
import { directory } from '@/pages/Record/Directory.nl';
import { medication } from '@/pages/Record/Medication.nl';
import { newComposition } from '@/pages/Record/NewComposition.nl';
import { problems } from '@/pages/Record/Problems.nl';
import { refused } from '@/pages/Record/Refused.nl';
import { results } from '@/pages/Record/Results.nl';
import { ehrStatus } from '@/pages/Record/Status.nl';
import { summary } from '@/pages/Record/Summary.nl';
import { tags } from '@/pages/Record/Tags.nl';
import { versions } from '@/pages/Record/Versions.nl';
import { retention } from '@/pages/Retention/Index.nl';
import type { Messages } from './en';

/** The viewer's own words in Dutch. */
export const nl: Messages = {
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
        access: 'Toegang',
        accessEdit: 'Toegangsinstellingen wijzigen',
        accessLog: 'Toegangslog',
        accessLogEntry: 'Vermelding',
        accessPolicy: 'Toegangsbeleid',
        aql: 'AQL',
        audit: 'Audittrail',
        build: 'Bouwen',
        care: 'Zorg',
        cohort: 'Cohort',
        compositions: 'Composities',
        console: 'Console',
        contributions: 'Bijdragen',
        dashboard: 'Overzicht',
        directory: 'Mappen',
        editComposition: 'Bewerken als nieuwe versie',
        editDirectory: 'Mappen bewerken',
        editParty: 'Bewerken',
        grants: 'Rollen en machtigingen',
        help: 'Help',
        importExtract: 'EHR Extract importeren',
        legalMarks: 'Juridische markeringen',
        medication: 'Medicatie',
        newComposition: 'Nieuwe compositie',
        newEhr: 'Nieuw EHR',
        newParty: 'Nieuwe partij',
        overview: 'Overzicht',
        parties: 'Partijen',
        party: 'Partij',
        patients: 'Patiënten',
        preferences: 'Voorkeuren',
        problems: 'Problemen',
        queries: 'Queries',
        query: 'Query',
        record: 'Dossier',
        records: 'Dossiers',
        registers: 'Registers',
        results: 'Uitslagen',
        retention: 'Bewaartermijnen',
        status: 'Status',
        storedQueries: 'Opgeslagen queries',
        tags: 'Tags',
        versions: 'Versies',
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
    },
    notices: {
        justificationEnded: 'U sloot het dossier dat u met een reden opende.',
        accessSaved: 'Het CDR heeft de nieuwe versie van de toegangsinstellingen opgeslagen.',
        careAdded: 'Het CDR heeft de zorgrelatie toegevoegd.',
        compositionCreated: 'Het CDR heeft de compositie vastgelegd.',
        compositionHeld: 'Het CDR houdt de compositie achter voor de persoon.',
        compositionReleased: 'Het CDR heeft de compositie vrijgegeven aan de persoon.',
        compositionSaved: 'Het CDR heeft de nieuwe versie van de compositie opgeslagen.',
        directoryRestored: 'Het CDR heeft de oudere versie als nieuwe bewaard.',
        directorySaved: 'Het CDR heeft de nieuwe versie van de mappen bewaard.',
        ehrCreated: 'Het CDR heeft het EHR gemaakt.',
        ehrDeleted: 'Het CDR heeft het EHR verwijderd.',
        extractImported: 'Het CDR heeft het EHR Extract geïmporteerd.',
        objectionRecorded: 'Het CDR heeft het bezwaar vastgelegd.',
        grantGiven: 'Het CDR heeft de rol gegeven.',
        pageExpired: 'De pagina is verlopen. Probeer het opnieuw.',
        partOfRefused: 'Het CDR heeft de partij aangemaakt maar weigerde het onderdeel van. Kies het hier opnieuw.',
        partyCreated: 'Het CDR heeft de partij aangemaakt.',
        partySaved: 'Het CDR heeft de nieuwe versie van de partij opgeslagen.',
        preferencesSaved: 'Uw voorkeuren zijn in deze browser bewaard.',
        querySaved: 'Het CDR heeft de opgeslagen query opgeslagen.',
        queryVersionDeleted: 'Het CDR heeft de versie van de opgeslagen query verwijderd.',
        restrictionLifted: 'Het CDR heeft de beperking opgeheven.',
        restrictionPlaced: 'Het CDR heeft de beperking ingesteld.',
        statusSaved: 'Het CDR heeft de nieuwe versie van de EHR-status opgeslagen.',
        tagRemoved: 'Het CDR heeft de tag verwijderd.',
        tagSet: 'Het CDR heeft de tag gezet.',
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
        readable: 'U ziet wat u van het CDR mag lezen. Het meldt niet wanneer het iets weglaat.',
        cut: 'Alleen de nieuwste {count} zijn gelezen. Het dossier bevat er meer.',
        holds: 'U opende dit dossier met een reden, tot {until}',
        holdsLine: 'Doel: {purpose}. Elke inzage tot dan wordt met uw reden vastgelegd.',
        holdsEnd: 'Nu beëindigen',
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
    // The words of each page, from the page's own file, in name order.
    access,
    accessLog,
    accessLogEntry,
    audit,
    build,
    care,
    cohort,
    composition,
    compositionEdit,
    compositions,
    contributions,
    dashboard,
    directory,
    ehrStatus,
    error,
    grants,
    help,
    importExtract,
    legalMarks,
    medication,
    newComposition,
    newEhr,
    parties,
    party,
    partyForm,
    patients,
    preferences,
    problems,
    query,
    refused,
    registers,
    results,
    retention,
    role,
    stored,
    summary,
    tags,
    versions,
};

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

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
        overview: 'Overzicht',
        dashboard: 'Dashboard',
        preferences: 'Voorkeuren',
        help: 'Help',
    },
    status: {
        up: 'CDR bereikbaar',
        down: 'CDR antwoordt niet',
    },
    notices: {
        pageExpired: 'De pagina is verlopen. Probeer het opnieuw.',
        preferencesSaved: 'Uw voorkeuren zijn in deze browser bewaard.',
    } as Record<string, string>,
    shortcuts: {
        general: 'Algemeen',
        search: 'Zoeken',
        list: 'Sneltoetsen',
        sidebar: 'De zijbalk tonen of verbergen',
        close: 'Een venster of menu sluiten',
        dashboard: 'Dashboard',
        help: 'Help',
    },
    error: {
        forbidden: 'U hebt geen toegang tot deze pagina',
        forbiddenLine: 'Het CDR geeft uw account geen toegang tot deze pagina. Vraag een beheerder om toegang.',
        notFound: 'Deze pagina bestaat niet',
        notFoundLine: 'Het adres klopt misschien niet, of de pagina is verplaatst.',
        unavailable: 'Het CDR is niet beschikbaar',
        unavailableLine: 'De viewer kon het CDR niet bereiken. Probeer het zo opnieuw.',
        back: 'Terug naar het dashboard',
    },
    failure: {
        forbidden: 'Het CDR weigerde uw account voor deze lezing.',
        refused: 'Het CDR weigerde deze lezing.',
        unreachable: 'Het CDR was niet bereikbaar.',
        unreadable: 'Het CDR antwoordde iets wat de viewer niet kan lezen.',
        status: 'Status {status}',
    } as Record<string, string>,
    dashboard: {
        title: 'Dashboard',
        line: 'Wat het CDR nu bevat.',
        ehrs: 'EHR’s',
        ehrsLine: '+{count} deze week, elk een patiëntdossier',
        compositions: 'Composities',
        compositionsLine: '+{count} vandaag, elke versie bewaard',
        templates: 'Templates',
        templatesLine: '{adl14} ADL 1.4 en {adl2} ADL 2',
        storedQueries: 'Opgeslagen queries',
        namespacesLine: '{count} namespaces',
        unread: 'Niet gelezen',
        committed: 'Vastgelegde composities per dag',
        committedLine: 'Alle EHR’s, op tijdstip van vastleggen',
        committedSeries: 'Vastgelegd',
        committedSummary: '{total} compositieversies vastgelegd in de laatste {days} dagen.',
        byNamespace: 'Opgeslagen queries per namespace',
        noNamespace: 'Zonder namespace',
        noQueries: 'Het CDR bevat geen opgeslagen query.',
    },
    preferences: {
        title: 'Voorkeuren',
        siteZone: 'De tijdzone van de locatie, {zone}',
    },
    help: {
        about: 'Help',
        viewer: 'FerroEHR Viewer',
        version: 'Versie',
        commit: 'Commit',
        built: 'Gebouwd',
        unnamed: 'Niet genoemd door deze build',
        licence: 'Licentie',
        organisation: 'Organisatie',
        specifications: 'Specificaties',
        specificationList:
            'openEHR RM 1.1.0; openEHR AM (ADL 1.4 en 2); openEHR ITS-REST 1.1.0; AQL 1.1.0; SMART App Launch 2.2.0',
        cdr: 'CDR',
        cdrVersion: 'FerroEHR {version}, ITS-REST {rest}',
        unreachable: 'Niet bereikbaar',
        components: 'Componenten',
        noNotes: 'De changelog heeft nog geen samenvatting van deze release.',
        tasks: {
            dashboard: {
                title: 'Het dashboard lezen',
                description: 'Wat het CDR bevat en wat het elke dag ontving.',
            },
            access: {
                title: 'Toegang en logging',
                description: 'Waarom elke lezing wordt vastgelegd, en wie uw toegang ziet.',
            },
            query: {
                title: 'Uw eerste query',
                description: 'AQL tegen het CDR via ITS-REST.',
            },
        },
        guides: {
            book: 'Het FerroEHR-boek',
            viewer: 'Handleiding van de viewer',
            administration: 'Handleiding voor beheer',
            api: 'REST API en OpenAPI',
            aql: 'AQL-naslag',
        },
    },
};

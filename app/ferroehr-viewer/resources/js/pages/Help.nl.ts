// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Help.en';

/** The words of `pages/Help.tsx` in Dutch. */
export const help: typeof en.help = {
    about: 'Help',
    viewer: 'FerroEHR Viewer',
    version: 'Versie',
    state: 'Status',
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
    manufacturer: 'Fabrikant',
    name: 'Naam',
    address: 'Postadres',
    contact: 'Contact',
    website: 'Website',
    noNotes: 'De changelog heeft nog geen samenvatting van deze release.',
    tasks: {
        dashboard: {
            title: 'Het overzicht lezen',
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
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    help: 'Help',
};

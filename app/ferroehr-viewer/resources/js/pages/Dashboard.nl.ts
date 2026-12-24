// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Dashboard.en';

/** The words of `pages/Dashboard.tsx` in Dutch. */
export const dashboard: typeof en.dashboard = {
    title: 'Overzicht',
    line: 'EHR’s en composities tellen de dossiers die u mag lezen en die doorzoekbaar zijn.',
    ehrs: 'EHR’s',
    ehrsLine: '+{count} deze week, elk een patiëntdossier',
    compositions: 'Composities',
    compositionsLine: '+{count} vandaag, elke versie bewaard',
    compositionsAll: 'Elke versie bewaard',
    templates: 'Templates',
    templatesLine: '{adl14} ADL 1.4 en {adl2} ADL 2',
    storedQueries: 'Opgeslagen queries',
    namespacesLine: { one: '{count} namespace', other: '{count} namespaces' },
    unread: 'Niet gelezen',
    committed: 'Vastgelegde composities per dag',
    committedLine: 'In de dossiers die u mag lezen, op tijdstip van vastleggen',
    committedSeries: 'Vastgelegd',
    committedSummary: '{total} compositieversies vastgelegd in de laatste {days} dagen.',
    committedUnread: 'De vastleggingsgeschiedenis kon niet worden gelezen.',
    byNamespace: 'Opgeslagen queries per namespace',
    noNamespace: 'Zonder namespace',
    noQueries: 'Het CDR bevat geen opgeslagen query.',
    attention: 'Vraagt aandacht',
    nothing: 'Niets vraagt aandacht.',
    unreadItem: 'De {part} kon niet worden gelezen',
    statusItem: 'Het CDR meldt {status}',
    failed: 'Mislukt',
    notUp: 'Niet in de lucht',
    parts: {
        ehrs: 'telling van EHR’s',
        compositions: 'telling van composities',
        templates: 'lijst van templates',
        storedQueries: 'lijst van opgeslagen queries',
        committed: 'vastleggingsgeschiedenis',
        server: 'CDR-status',
    } as Record<string, string>,
    server: 'Het CDR',
    serverStatus: 'Status',
    serverRelease: 'Release',
    serverRestApi: 'ITS-REST',
    up: 'In de lucht',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    dashboard: 'Overzicht',
};

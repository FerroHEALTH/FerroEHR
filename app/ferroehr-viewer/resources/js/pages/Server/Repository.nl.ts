// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Repository.en';

/** The words of `pages/Server/Repository.tsx` in Dutch. */
export const serverRepository: typeof en.serverRepository = {
    title: 'Repository',
    line: 'De identiteit van de repository en wat die bevat.',
    identity: 'Identiteit',
    systemId: 'Systeem-id',
    notSet: 'Niet ingesteld',
    versionScheme: 'Schema van versie-id',
    profile: 'Profiel',
    contents: 'Inhoud',
    contentsLine: 'EPD’s en composities tellen dossiers die niet doorzoekbaar zijn niet mee.',
    ehrs: 'EPD’s',
    compositions: 'Composities',
    parties: 'Partijen',
    templates: 'Templates',
    storedQueries: 'Opgeslagen queries',
    byCommand: 'Op de machine van het CDR',
    byCommandLine: 'Wie het CDR beheert, doet dit met een commando. Het archief van een dump bevat patiëntgegevens.',
    dump: 'De opslag dumpen',
    load: 'Een archief laden',
    compare: 'De twee bewaarde kopieën van elke versie vergelijken',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverRepository: 'Repository',
};

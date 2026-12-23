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
    versions: 'Versies van composities',
    contributions: 'Bijdragen',
    parties: 'Partijen',
    templates: 'Templates',
    storedQueries: 'Opgeslagen queries',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverRepository: 'Repository',
};

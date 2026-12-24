// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Api.en';

/** The words of `pages/Server/Api.tsx` in Dutch. */
export const serverApi: typeof en.serverApi = {
    title: 'API en SMART',
    line: 'Wat het CDR bedient en hoe clients erbij inloggen.',
    openapi: 'OpenAPI-document',
    interfaces: 'Interfaces',
    interface: 'Interface',
    version: 'Versie',
    base: 'Basispad',
    itsRest: 'openEHR ITS-REST',
    aql: 'AQL',
    rm: 'openEHR-referentiemodel',
    admin: 'Beheer-API',
    management: 'Management',
    ownExtension: 'FerroEHR',
    smart: 'SMART App Launch 2.2.0',
    smartOff:
        'Dit CDR biedt geen SMART-discoverydocument aan. discovery = true onder [auth.smart] in ferroehr.toml zet het aan.',
    issuer: 'Uitgever',
    grants: 'Grant-typen',
    pkce: 'PKCE',
    pkceNone: 'Niet aangeboden',
    scopes: 'Scopes',
    capabilities: 'Mogelijkheden',
    discovery: '/.well-known/smart-configuration',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverApi: 'API en SMART',
};

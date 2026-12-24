// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Api.tsx` in English. */
export const serverApi = {
    title: 'API and SMART',
    line: 'What the CDR serves and how clients sign in to it.',
    openapi: 'OpenAPI document',
    interfaces: 'Interfaces',
    interface: 'Interface',
    version: 'Version',
    base: 'Base path',
    itsRest: 'openEHR ITS-REST',
    aql: 'AQL',
    rm: 'openEHR Reference Model',
    admin: 'Admin API',
    management: 'Management',
    ownExtension: 'FerroEHR',
    smart: 'SMART App Launch 2.2.0',
    smartOff:
        'This CDR serves no SMART discovery document. discovery = true under [auth.smart] in ferroehr.toml turns it on.',
    issuer: 'Issuer',
    grants: 'Grant types',
    pkce: 'PKCE',
    pkceNone: 'Not offered',
    scopes: 'Scopes',
    capabilities: 'Capabilities',
    discovery: '/.well-known/smart-configuration',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverApi: 'API and SMART',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverApi: typeof serverApi;
    }
    interface PageNav {
        serverApi: string;
    }
}

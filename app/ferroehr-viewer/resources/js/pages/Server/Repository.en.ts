// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Repository.tsx` in English. */
export const serverRepository = {
    title: 'Repository',
    line: "The repository's identity and what it holds.",
    identity: 'Identity',
    systemId: 'System id',
    notSet: 'Not set',
    versionScheme: 'Version id scheme',
    profile: 'Profile',
    contents: 'Contents',
    contentsLine: 'EHRs and compositions leave out every record that is not queryable.',
    ehrs: 'EHRs',
    compositions: 'Compositions',
    versions: 'Composition versions',
    contributions: 'Contributions',
    parties: 'Parties',
    templates: 'Templates',
    storedQueries: 'Stored queries',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverRepository: 'Repository',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverRepository: typeof serverRepository;
    }
    interface PageNav {
        serverRepository: string;
    }
}

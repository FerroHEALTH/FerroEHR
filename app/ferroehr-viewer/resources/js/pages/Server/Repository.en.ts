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
    parties: 'Parties',
    templates: 'Templates',
    storedQueries: 'Stored queries',
    byCommand: 'On the machine of the CDR',
    byCommandLine: 'Whoever runs the CDR does these with a command. The archive of a dump holds patient data.',
    dump: 'Dump the repository',
    load: 'Load an archive',
    compare: 'Compare the two stored copies of each version',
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

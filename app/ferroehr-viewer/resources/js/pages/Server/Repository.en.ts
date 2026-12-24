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
    archive: 'Dump and load',
    archiveLine: "Write every EHR and party to an archive on the CDR's own file system, or read one back.",
    dump: 'Dump…',
    dumpTitle: 'Dump the repository?',
    dumpLine:
        'The CDR writes every EHR and every party it holds to the location you name. The archive holds patient data: keep it as you keep the repository. A large repository takes a while.',
    dumpConfirm: 'Dump repository',
    load: 'Load…',
    loadTitle: 'Load an archive into this repository?',
    loadLine:
        'The CDR reads the archive at the location you name and adds what it holds. It leaves out an EHR or a party whose id this repository already has.',
    loadConfirm: 'Load archive',
    location: 'Location on the CDR',
    locationLine: "A folder on the CDR server's file system, not on your computer.",
    format: 'Content',
    compression: 'Container',
    loose: 'Loose files',
    archiveStays:
        'Keep this page open until the outcome shows. When you leave, the CDR goes on, and only its log says how it ended.',
    starting: 'The CDR begins…',
    atWork: 'EHRs done: {ehrs}. Parties done: {parties}.',
    atWorkOf: 'EHRs done: {ehrs} of {total}. Parties done: {parties}.',
    archiveRole: "Needs the CDR's admin API and its ADMIN role.",
    dumped: 'The CDR dumped every EHR and party to {at}.',
    loaded: 'The CDR loaded the whole archive at {at}.',
    leftOut: 'Left out: {count}. Everything else is done.',
    leftOutCaption: 'What the CDR left out',
    entity: 'Entity',
    reason: 'Why',
    noReason: 'The CDR gives no reason.',
    incomplete: 'Loaded, but naming a party that neither the archive nor this repository holds: {count}.',
    incompleteCaption: 'What the CDR loaded without a party it names',
    unknown: {
        dump: 'The viewer got no complete answer, so it does not know how the dump ended. It may still run. Look at the location on the CDR: `manifest.json`, `archive.zip` or `archive.7z` is there only when the dump is complete. You can ask for the same dump again: the CDR refuses it while the first one runs, and once it is complete.',
        load: 'The viewer got no complete answer, so it does not know how the load ended. It may still run. Reload this page: the counts under Contents show how far it came. You can load the same archive again: the CDR refuses it while the first load runs, and after that leaves out what it already has.',
    },
    refusals: {
        'dump-400': 'The CDR does not take this location, content or container.',
        'dump-405': 'The admin API of this CDR is off.',
        'dump-409':
            'This location already holds an archive, or a dump to it still runs. The CDR left it as it is: name another location, or wait.',
        'dump-500': 'The CDR could not write to this location.',
        'load-400': 'The archive at this location is damaged or incomplete, or holds media this CDR has no store for.',
        'load-405': 'The admin API of this CDR is off.',
        'load-409': 'A load of this archive still runs. Wait until it ends, then load again for what is missing.',
        'load-500': 'This location holds no archive, or the CDR may not read it.',
    } as Record<string, string>,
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

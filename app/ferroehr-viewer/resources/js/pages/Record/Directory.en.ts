// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Directory.tsx` and `DirectoryEdit.tsx` in English. */
export const directory = {
    tab: 'Directory',
    title: 'Directory',
    folders: 'Folders',
    version: 'Version {number}',
    olderLine: 'This is an older version.',
    current: 'Show the current version',
    path: 'Show one folder by path',
    pathShow: 'Show',
    pathMissing: 'No folder has this path.',
    references: { one: '{count} reference', other: '{count} references' },
    noReferences: 'This folder holds no references.',
    composition: 'Composition',
    template: 'Template',
    committed: 'Committed',
    unknown: 'Not a composition of this record',
    unnamed: 'The CDR did not answer the names of the compositions, so each reference shows its id.',
    none: 'This record has no directory.',
    versions: 'Directory versions',
    versionHead: 'Version',
    committer: 'Committer',
    actions: 'Actions',
    currentMark: '(current)',
    system: 'The CDR',
    showOlder: 'Show older versions',
    restore: 'Restore…',
    restoreTitle: 'Restore version {number}?',
    restoreLine: 'The CDR saves its folders as a new version. The versions in between stay.',
    restoreConfirm: 'Restore',
    edit: 'Edit the directory',
    back: 'Directory',
    addTop: 'Add a top folder',
    addSub: 'Add a subfolder',
    remove: 'Remove this folder',
    move: 'Move this folder',
    steps: { up: 'Move up', down: 'Move down', in: 'Move into the folder above', out: 'Move out of its folder' },
    name: 'Folder name',
    editLine:
        'Drag a folder to move it, or use its menu. A composition reference moves with its folder; removing a folder never deletes a composition.',
    empty: 'The directory has no folders below its root.',
    savesAs: 'Saves as',
    replaces: 'Replaces',
    versionValue: 'version {number}',
    reason: 'Reason',
    save: 'Save version {number}',
    saveNew: 'Save a new version',
    cancel: 'Cancel',
    stale: 'Someone saved a newer version meanwhile. Open the directory again.',
    unfit: 'These folders do not fit the version you opened. Open the directory again.',
    nameError: 'Name this folder.',
    reasonErrors: {
        reason: 'Say why the directory changes.',
        reasonLength: 'Keep the reason under 500 characters.',
        reasonText: 'The reason takes letters without accents, digits and punctuation, and no double quote.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    directory: 'Directory',
    editDirectory: 'Edit the directory',
};

/** What the shell says once after a write of this page. */
export const notices = {
    directoryRestored: 'The CDR saved the older version as a new one.',
    directorySaved: 'The CDR saved the new version of the directory.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        directory: typeof directory;
    }
    interface PageNav {
        directory: string;
        editDirectory: string;
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Composition.tsx` in English. */
export const composition = {
    nearby: 'Compositions of this record',
    reading: 'Reading',
    document: 'Document',
    views: 'Views of this composition',
    templateLine: 'Template {template}',
    versionOf: 'Version {number} of {latest}',
    versions: 'Versions',
    setting: 'Setting',
    facility: 'Facility',
    composer: 'Composer',
    language: 'Language',
    start: 'Start time',
    sources: 'Template and archetypes',
    format: 'Format',
    documentLabel: 'The composition as {format}',
    loading: 'Reading the composition from the CDR…',
    deleted: 'This version records the deletion of the composition, so it holds no content.',
    empty: 'This entry records no value.',
    unnamed: 'Unnamed',
    edit: 'Edit as a new version',
    deletedTitle: 'Deleted composition',
    more: 'More',
    delete: 'Delete composition',
    deleteTitle: 'Delete {name}?',
    deleteLine:
        'The record then holds a deleted version of this composition, and lists and queries no longer show it. Version {number} and any before it stay readable under Versions.',
};

/** What the shell says once after a write of this page. */
export const notices = {
    compositionDeleted: 'The CDR deleted the composition. Its earlier versions stay readable.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        composition: typeof composition;
    }
}

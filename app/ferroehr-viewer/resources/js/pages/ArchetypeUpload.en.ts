// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/ArchetypeUpload.tsx` in English. */
export const archetypeUpload = {
    title: 'Upload an archetype',
    line: 'Add an archetype so templates can use it.',
    format: 'Format',
    file: 'Archetype file',
    fileLine14: 'An ADL 1.4 archetype, .adl',
    fileLine2: 'An ADL 2 archetype, .adls',
    parsed: 'Parsed',
    unparsed: 'No archetype id found',
    noId: 'No archetype id',
    concept: 'Concept',
    lifecycle: 'Lifecycle',
    parent: 'Specialises',
    languages: 'Languages',
    none: 'None',
    notStated: 'Not stated',
    replaces: 'The CDR holds an archetype with this id. This upload replaces it.',
    upload: 'Upload the archetype',
    cancel: 'Cancel',
    how: 'What happens',
    how14: 'The CDR validates the file. An ADL 1.4 archetype replaces the one stored with the same id.',
    how2: 'The CDR validates the file and refuses an ADL 2 id it already holds. Upload a new version instead.',
    howAudited: 'The upload is recorded in the audit trail with your name.',
    errors: {
        adl: 'Choose ADL 1.4 or ADL 2.',
        file: 'Choose an archetype file.',
        unread: 'The file could not be read. Choose it again.',
        held: 'The CDR already holds an archetype with this id.',
        refused: 'The CDR refused this file as an archetype of this release.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    uploadArchetype: 'Upload',
};

/** What the shell says once after a write of the page. */
export const notices = {
    archetypeUploaded: 'The CDR stored the archetype.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        archetypeUpload: typeof archetypeUpload;
    }
    interface PageNav {
        uploadArchetype: string;
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/TemplateUpload.tsx` in English. */
export const templateUpload = {
    title: 'Upload a template',
    line: 'Add an operational template. Compositions are validated against it from the moment it is in.',
    format: 'Format',
    file: 'Template file',
    fileLine14: 'An ADL 1.4 operational template, .opt',
    fileLine2: 'An ADL 2 operational template, .adlt',
    parsed: 'Parsed',
    unparsed: 'No template id found',
    noId: 'No template id',
    caption: 'The archetypes the template names',
    archetype: 'Archetype it uses',
    here: 'Here',
    yes: 'Yes',
    no: 'No',
    unknown: 'unknown',
    upload: 'Upload the template',
    cancel: 'Cancel',
    how: 'What happens',
    howValidated:
        'The CDR validates the file and refuses an id it already holds. A template in use by compositions cannot be replaced, only versioned.',
    howAudited: 'The upload is recorded in the audit trail with your name.',
    errors: {
        adl: 'Choose ADL 1.4 or ADL 2.',
        file: 'Choose a template file.',
        unread: 'The file could not be read. Choose it again.',
        held: 'The CDR already holds a template with this id.',
        refused: 'The CDR refused this file as a template of this release.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    uploadTemplate: 'Upload',
};

/** What the shell says once after a write of the page. */
export const notices = {
    templateUploaded: 'The CDR stored the template.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        templateUpload: typeof templateUpload;
    }
    interface PageNav {
        uploadTemplate: string;
    }
}

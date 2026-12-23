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
};

/** The words of a recorded value and of what the record says about it (`lib/rm.ts`), in English. */
export const values = {
    yes: 'Yes',
    no: 'No',
    /** The openEHR normal statuses (RM 1.2.0 `data_types`, Normal and Reference Ranges). */
    normal: {
        HHH: 'Critically high',
        HH: 'Abnormally high',
        H: 'Borderline high',
        N: 'Normal',
        L: 'Borderline low',
        LL: 'Abnormally low',
        LLL: 'Critically low',
    } as Record<string, string>,
    normalRange: 'Normal: {range}',
    /** How a mapped term lies to the text (RM 1.2.0 `TERM_MAPPING.match`). */
    matches: {
        '=': 'Same as {code}',
        '>': 'Broader term {code}',
        '<': 'Narrower term {code}',
        '?': 'Related term {code}',
    } as Record<string, string>,
    language: 'Written in {code}',
    link: 'Link {uri}',
    type: 'Type {value}',
    issuer: 'Issued by {value}',
    assigner: 'Assigned by {value}',
    bytes: '{value} bytes',
    formalism: 'Written as {value}',
    terminal: 'Final state',
    absent: 'Not recorded: {why}',
};

declare module '@/lang/compose' {
    interface PageMessages {
        composition: typeof composition;
        values: typeof values;
    }
}

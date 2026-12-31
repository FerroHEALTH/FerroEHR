// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Composition.tsx` in English. */
export const composition = {
    nearby: 'Compositions of this record',
    reading: 'Reading',
    document: 'Document',
    views: 'Views of this composition',
    templateLine: 'Template {template}',
    newest: 'Version {number}, the newest',
    older: 'Version {number}, the newest is {latest}',
    received: 'Received from {system}',
    committedThere: 'Committed there {time}, {by}',
    storedHere: 'Stored here {time}, {by}',
    versions: 'Versions',
    sources: 'Template and archetypes',
    format: 'Format',
    documentLabel: 'The composition as {format}',
    loading: 'Reading the composition from the CDR…',
    showImage: 'Show image',
    imageLoading: 'Reading the image from the CDR…',
    imageMissing: 'Image missing',
    imageMissingWhy: 'This document names an image that is not in the image store.',
    imageNotShown: 'This image cannot be shown here.',
    deleted: 'This version records the deletion of the composition, so it holds no content.',
    empty: 'This entry records no value.',
    unnamed: 'Unnamed',
    unnamedSection: 'Section without a name',
    emptySection: 'This section holds no entry.',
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
    /** What an entry and its composition say around their values. */
    entry: {
        setting: 'Setting',
        facility: 'Facility',
        location: 'Location',
        composer: 'Composer',
        start: 'Start time',
        end: 'End time',
        entryLanguage: 'Language',
        territory: 'Territory',
        participant: 'Participant',
        subject: 'Subject',
        about: 'About {who}, not the patient',
        another: 'another person',
        patient: 'The patient',
        provider: 'Information from',
        guideline: 'Guideline',
        workflow: 'Workflow',
        origin: 'Measured from',
        period: 'Every',
        duration: 'Lasted',
        summary: 'Summary',
        over: '{function} over {width}',
        samples: '{count} samples',
        state: 'State of the patient',
        protocol: 'Protocol',
        time: 'Time',
        current: 'State',
        step: 'Step',
        transition: 'Transition',
        reason: 'Reason',
        order: 'Carries out',
        narrative: 'Instruction',
        expiry: 'Expires',
        asserted: 'Last confirmed',
        timing: 'Timing',
        linked: 'Link',
        source: 'Source system',
        feeder: 'Sent by system',
        /** The openEHR group `event math function`. */
        functions: {
            '640': 'Actual value',
            '144': 'Maximum',
            '145': 'Minimum',
            '146': 'Mean',
            '147': 'Change',
            '148': 'Total',
            '149': 'Variation',
            '267': 'Mode',
            '268': 'Median',
            '521': 'Decrease',
            '522': 'Increase',
        } as Record<string, string>,
        /** The openEHR group `instruction states`. */
        states: {
            '245': 'Active',
            '524': 'Initial',
            '526': 'Planned',
            '527': 'Postponed',
            '528': 'Cancelled',
            '529': 'Scheduled',
            '530': 'Suspended',
            '531': 'Aborted',
            '532': 'Completed',
            '533': 'Expired',
        } as Record<string, string>,
    },
};

declare module '@/lang/compose' {
    interface PageMessages {
        composition: typeof composition;
        values: typeof values;
    }
}

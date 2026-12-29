// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/LegalMarks.tsx` in English. */
export const legalMarks = {
    tab: 'Legal marks',
    title: 'Legal marks',
    line: 'The four marks the law asks a repository to hold beside its content. Each write waits behind a confirmation.',
    restriction: 'Restriction of processing',
    restrictionLine: 'GDPR Art. 18. Every request, newest first; a lift keeps the request.',
    restrictionCaption: 'Restrictions of processing of this record',
    place: 'Place a restriction',
    ground: 'Ground',
    covers: 'Covers',
    placed: 'Placed',
    lifted: 'Lifted',
    open: 'Open',
    whole: 'Whole EHR',
    unnamed: 'A composition whose name was not read',
    noRestriction: 'No restriction was ever requested for this record.',
    grounds: {
        'gdpr-18-1-a': 'Accuracy contested by the person',
        'gdpr-18-1-b': 'Processing unlawful, person asked to restrict',
        'gdpr-18-1-c': 'No longer needed, kept for a legal claim',
        'gdpr-18-1-d': 'Objection awaiting verification',
        national: 'A member-state rule',
    } as Record<string, string>,
    lift: 'Lift',
    liftTitle: 'Lift the restriction',
    liftLine: 'GDPR Art. 18(3). Tell the person before you lift it. The register keeps the request.',
    liftConfirm: 'Lift restriction',
    placeTitle: 'Place a restriction of processing',
    placeLine:
        'GDPR Art. 18. While it stands, the covered data is stored but not used, except for the person or a legal claim.',
    placeConfirm: 'Place restriction',
    groundError: 'Choose the ground of the restriction.',
    note: 'Note',
    noted: 'Note recorded',
    noteError: 'Write the note in at most 500 characters.',
    objection: 'Objection to research processing',
    objectionLine: 'GDPR Art. 21(6).',
    record: 'Record an objection',
    objectionState: 'Objection',
    stands: 'Stands',
    none: 'None',
    objected: 'Objected',
    override: 'Public-interest override',
    objectTitle: 'Record an objection to research processing',
    objectLine: 'GDPR Art. 21(6). The record leaves research cohorts and pseudonymised exports from the next run.',
    objectConfirm: 'Record objection',
    delay: 'Access delay',
    delayLine: 'EHDS Art. 3(3). Compositions held from the person until a professional releases them.',
    delayCaption: 'Compositions held from the person',
    holdOne: 'Hold a composition',
    composition: 'Composition',
    start: 'Start of the composition',
    objectId: 'Composition id',
    heldSince: 'Held since',
    openFirst: 'Its name is not known here. Open it first to see what this is about.',
    openComposition: 'Open the composition',
    basis: 'Basis',
    ends: 'Ends',
    release: 'Release',
    releaseOpen: 'Release…',
    released: 'Released {date}',
    byCategory: 'Held by its category',
    holdEnded: 'Ended',
    choicesUnread: 'The CDR did not list the compositions ({status}), so none can be chosen here now.',
    choicesUnreadPlain: 'The CDR did not list the compositions, so none can be chosen here now.',
    choicesCapped: 'Only the newest {count} compositions of this record can be chosen here.',
    noChoices: 'You can read no composition in this record, so there is none to hold.',
    choicesArchived: 'This record is archived, so its compositions are not listed and none can be chosen here.',
    noDelay: 'No composition is held from the person.',
    releaseTitle: 'Release the composition to the person',
    releaseLine: 'EHDS Art. 3(3). Release it once a health professional has explained it to the person.',
    releaseConfirm: 'Release composition',
    retention: 'Retention',
    retentionLine: 'The jurisdiction, anchor and holds that decide when this record may be disposed of.',
    jurisdiction: 'Jurisdiction',
    anchor: 'Anchor',
    noAnchor: 'Not recorded',
    ehrHold: 'EHR-wide hold',
    objectsHeld: 'Objects held',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    legalMarks: 'Legal marks',
};

/** What the shell says once after a write of this page. */
export const notices = {
    compositionHeld: 'The CDR holds the composition from the person.',
    compositionReleased: 'The CDR released the composition to the person.',
    objectionRecorded: 'The CDR recorded the objection.',
    restrictionLifted: 'The CDR lifted the restriction.',
    restrictionPlaced: 'The CDR placed the restriction.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        legalMarks: typeof legalMarks;
    }
    interface PageNav {
        legalMarks: string;
    }
}

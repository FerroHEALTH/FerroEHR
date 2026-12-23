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
    unnamed: 'A composition no longer listed',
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
    basis: 'Basis',
    ends: 'Ends',
    release: 'Release',
    releaseOpen: 'Release…',
    released: 'Released {date}',
    byCategory: 'Held by its category',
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
    holdDisposal: 'Hold from disposal',
    disposalTitle: 'Hold this record from disposal',
    disposalLine: 'A hold keeps the record past its retention period until you lift it.',
    disposalConfirm: 'Place hold',
    disposalGroundLine: 'Such as a pending legal claim. The register keeps it with the hold.',
    disposalGroundError: 'Say why the record is held, in at most 500 characters.',
    disposalHeldAlready: 'The record is held from disposal already.',
    jurisdictionLine: 'This record has none recorded yet. The retention rules go by it.',
    jurisdictionError: 'Name the jurisdiction the retention rules go by.',
    liftDisposal: 'Lift the hold',
    liftDisposalTitle: 'Lift the hold from disposal',
    liftDisposalLine:
        'The retention period decides again when this record may be disposed of. The ground of the hold goes with it.',
    liftDisposalConfirm: 'Lift hold',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    legalMarks: 'Legal marks',
};

/** What the shell says once after a write of this page. */
export const notices = {
    compositionHeld: 'The CDR holds the composition from the person.',
    compositionReleased: 'The CDR released the composition to the person.',
    disposalHeld: 'The CDR holds the record from disposal.',
    disposalReleased: 'The CDR lifted the hold from disposal.',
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

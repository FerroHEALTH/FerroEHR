// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Record/Care.tsx` in English. */
export const care = {
    tab: 'Care',
    title: 'Care',
    line: 'The CDR decides which relationships you may read.',
    caption: 'The care relationships of this record',
    ended: 'Ended ones too',
    liveOn: 'Live on',
    carer: 'Carer',
    role: 'Care role',
    period: 'Period',
    path: 'Path',
    state: 'State',
    span: '{from} to {until}',
    open: 'open',
    paths: { direct: 'Direct', team: 'Through the team' } as Record<string, string>,
    states: { live: 'Live', planned: 'Not yet live', ended: 'Ended' } as Record<string, string>,
    unread: 'Not read ({status})',
    unreadPlain: 'Not read',
    none: 'No care relationship is live on this day.',
    noneAtAll: 'This record has no care relationships.',
    noSubject: 'This record names no subject, so it has no care relationships.',
    roles: 'Care roles use HL7_ParticipationType codes; the CDR checks each against the value set the access policy binds.',
};

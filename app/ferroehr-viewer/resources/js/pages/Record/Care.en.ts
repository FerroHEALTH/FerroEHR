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
    states: {
        live: 'Live',
        planned: 'Not yet live',
        ended: 'Ended',
        grace: 'Ended',
        unreadable: 'Gives no access',
        uncounted: 'Not in use, gives no access',
    } as Record<string, string>,
    graceUntil: 'Access until {date}',
    unsure: 'The access policy can let a relationship that ended give access a little longer. It was not read, so this page cannot say which.',
    periodUnread: 'No valid period',
    episode: 'Only the episode',
    unread: 'Not read ({status})',
    unreadPlain: 'Not read',
    none: 'No care relationship is live on this day.',
    noneAtAll: 'This record has no care relationships.',
    noSubject: 'This record names no subject, so it has no care relationships.',
    roles: 'Care roles use HL7_ParticipationType codes; the CDR checks each against the value set the access policy binds.',
    add: 'Add a care relationship',
    addLine: 'The carer gets access to this record for the period you set. The patient sees it on their care team.',
    addConfirm: 'Add relationship',
    cancel: 'Cancel',
    searchCarer: 'Search a person, group or organisation',
    carerLine: 'Or through a group the carer belongs to.',
    provider: 'Provider',
    providerLine: 'The organisation in whose care the relationship is.',
    searchProvider: 'Search an organisation',
    unnamed: 'No name',
    chooseRole: 'Choose a role',
    rolesReading: 'Reading the care roles…',
    rolesUnread: 'The care roles could not be read, so only the general role is offered.',
    rolesMissing:
        'The terminology server has no care roles, so only the general role is offered. An administrator loads the value set {set} there.',
    from: 'From',
    until: 'Until',
    untilLine: 'Empty leaves the end to the access policy.',
    errors: {
        carer: 'Choose a carer.',
        carerSelf: 'The carer is the subject of this record.',
        role: 'Choose a care role.',
        provider: 'Choose a provider.',
        from: 'Give the first day.',
        until: 'The last day is before the first.',
        untilNeeded: 'The access policy asks for a last day in this role.',
        untilRefused: 'The access policy does not allow this role for so long. Choose an earlier last day.',
    } as Record<string, string>,
    refusals: {
        '403': 'Your role may not add care relationships to this record.',
        '422': 'The access policy does not accept this relationship.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    care: 'Care',
};

/** What the shell says once after a write of this page. */
export const notices = {
    careAdded: 'The CDR added the care relationship.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        care: typeof care;
    }
    interface PageNav {
        care: string;
    }
}

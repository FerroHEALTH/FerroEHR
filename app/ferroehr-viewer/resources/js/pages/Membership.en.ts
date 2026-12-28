// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of a membership in English: `pages/Membership.tsx` and `components/AddMembership.tsx`. */
export const membership = {
    title: 'Membership',
    heading: '{member} in {team}',
    unnamed: 'No name',
    member: 'Member',
    team: 'Team or unit',
    role: 'Role in the team',
    noRole: 'No role',
    period: 'Period',
    span: '{from} to {until}',
    spanTo: 'until {until}',
    spanless: 'No first or last day',
    open: 'open',
    owner: 'Kept by',
    ownerCdr: 'The CDR',
    ownerProvider: 'The identity provider',
    owned: 'The identity provider keeps this membership. Change it there: a change made here would not last.',
    states: { live: 'In force', planned: 'Not begun', ended: 'Ended', unreadable: 'Gives no access' } as Record<
        string,
        string
    >,
    created: 'Added',
    logged: 'Your view of this membership is logged.',
    add: 'Add a membership',
    addToPerson: 'Makes {party} a member of a care team or unit.',
    addToTeam: 'Makes a person a member of {party}.',
    addConfirm: 'Add membership',
    search: 'Name or identifier',
    from: 'From',
    until: 'Until',
    untilLine: 'The last day. Leave it empty while the membership is open.',
    effect: 'What this does',
    effectAlways: '{member} may open the records of the patients in the care of {team}, with no first or last day.',
    effectFrom: 'From {from}, {member} may open the records of the patients in the care of {team}.',
    effectTo: '{member} may open the records of the patients in the care of {team}, until {until}.',
    effectSpan: 'From {from} until {until}, {member} may open the records of the patients in the care of {team}.',
    effectPolicy:
        'The access policy still decides each access, such as what a role may see. A membership you write for yourself opens nothing.',
    audited: 'The CDR stores this as a version with your name.',
    cancel: 'Cancel',
    change: 'Change…',
    changeTitle: 'Change the membership',
    changeLine: 'Saves a new version. What you leave as it is stays as it is.',
    save: 'Save',
    kept: 'Stored as {value}. It stays unless you choose another.',
    end: 'End…',
    endTitle: 'End this membership?',
    endLine:
        'From today, {member} can no longer open the records of the patients in the care of {team} through this membership. The CDR keeps its history.',
    endConfirm: 'End membership',
    stale: 'Someone saved a newer version since this page opened. Open the membership again.',
    notBegun: 'This membership has not begun, so it cannot be ended. Change its period.',
    outOfUse: 'This membership is stored as inactive or abandoned, so it is not changed here.',
    errors: {
        other: 'Choose a person and a care team or unit.',
        from: 'Give the first day.',
        until: 'The last day is before the first.',
    } as Record<string, string>,
    refusals: {
        '403': 'You may not write memberships. An administrator or the roster system does.',
        '422': 'The CDR does not accept this member, team or period.',
    } as Record<string, string>,
};

/** The page's name in the breadcrumbs. */
export const nav = {
    membership: 'Membership',
};

/** What the shell says once after a write of this page. */
export const notices = {
    membershipAdded: 'The CDR stored the membership.',
    membershipChanged: 'The CDR saved the membership.',
    membershipEnded: 'The membership has ended.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        membership: typeof membership;
    }
    interface PageNav {
        membership: string;
    }
}

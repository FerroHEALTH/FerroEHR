// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Party.tsx` in English. */
export const party = {
    title: 'Party',
    edit: 'Edit',
    views: 'Views of this party',
    unnamed: 'No name',
    versionLine: 'version {version}',
    identifierLabel: 'the identifier of {name}',
    revealRefused: 'The CDR did not reveal the identifier.',
    relationships: 'Relationships',
    noRelationships: 'This party takes part in no relationship you may read.',
    noMoreRelationships: 'No more relationships.',
    // The kinds of relationship the access terminology names.
    relationshipCodes: {
        acts_for: 'Acts for',
        member_of: 'Member of',
        related_to: 'Related to',
        represents: 'Represents',
        under_care_of: 'Under the care of',
    } as Record<string, string>,
    otherParty: 'Other party',
    relationship: 'Relationship',
    direction: 'Direction',
    period: 'Period',
    periodRange: '{from} to {to}',
    outgoing: 'Outgoing',
    incoming: 'Incoming',
    open: 'open',
    unknown: 'unknown',
    details: 'Details',
    noDetails: 'This party holds no details.',
    languages: 'Languages',
    identifiers: 'Identifiers',
    noIdentifiers: 'This party holds no identifier.',
    type: 'Type',
    id: 'Id',
    issuer: 'Issuer',
    versions: 'Versions',
    version: 'Version',
    saved: 'Saved',
    by: 'By',
    versionsNote: 'Parties are versioned like compositions; an older version stays readable.',
    logged: 'Your view of this party is logged.',
    care: 'Care',
    careCaption: 'The care relationships that reach this party',
    careOfTeam: 'Patients this party cares for today. Its members hold these care relationships.',
    careOfCarer: 'Patients this party cares for today, itself or as a member of a team.',
    careLogged: 'Your view of this list is logged for each patient on it.',
    patient: 'Patient',
    careRole: 'Care role',
    since: 'Since',
    members: 'Members',
    memberCount: { one: '{count} member', other: '{count} members' },
    heldBy: 'Held by',
    heldDirectly: 'This party itself',
    noCare: 'No care relationship you may read reaches this party today.',
    noMoreCare: 'No more care relationships.',
    contributions: 'Contributions',
    contributionsCaption: 'The changes to compositions by this party and its members',
    contributionsLine:
        'Changes to compositions that this party and its members of today committed. Deletions and changes to the EHR status, the directory and the access settings are not listed.',
    contributionsLogged: 'Your view of this list is logged for each record on it.',
    committed: 'Committed',
    change: 'Change',
    changedComposition: '{name}, version {version}',
    days: 'Days',
    lastWeek: 'The last week',
    noContributions: 'No change to a composition you may read on {days}.',
    noMoreContributions: 'No more changes on these days.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    party: 'Party',
};

declare module '@/lang/compose' {
    interface PageMessages {
        party: typeof party;
    }
    interface PageNav {
        party: string;
    }
}

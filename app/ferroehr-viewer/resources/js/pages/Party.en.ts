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
    add: {
        title: 'Add a relationship',
        line: 'Relationships connect {party} to another party, for example the organisation it is part of.',
        other: 'Other party',
        otherParty: 'the other party',
        search: 'Search parties by name or identifier',
        relationship: 'Relationship',
        relationshipPlaceholder: 'Part of, Employed by, Consults',
        relationshipLine: 'A name of your own. It gives nobody access to a record.',
        direction: 'Direction',
        outgoing: 'Outgoing: from {party} to {other}',
        incoming: 'Incoming: from {other} to {party}',
        from: 'From',
        to: 'To',
        toLine: 'Leave it empty while it is open.',
        confirm: 'Add relationship',
        cancel: 'Cancel',
        refusals: {
            '404': 'The CDR no longer holds one of the two parties.',
            '412': 'Someone saved a newer version of the party in the meantime. Add the relationship again.',
            '422': 'The CDR refused the relationship as it is written here.',
        } as Record<string, string>,
        errors: {
            other: 'Choose a party from the search.',
            name: 'Name the relationship.',
            nameLength: 'A relationship name holds at most 200 characters.',
            membership: 'A membership decides who may open records, so it is not added here. Use Add a membership.',
            direction: 'Choose a direction.',
            lifecycle:
                'The party the relationship starts from is inactive or abandoned. Give it another state with Edit on its page first.',
            period: 'The last day cannot be before the first.',
        } as Record<string, string>,
    },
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
    byCommand: 'Whoever runs the CDR archives, restores and deletes a party, and changes a binding key, with',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    party: 'Party',
};

/** What the shell says once after a write of the page. */
export const notices = {
    relationshipAdded: 'The CDR stored the relationship.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        party: typeof party;
    }
    interface PageNav {
        party: string;
    }
}

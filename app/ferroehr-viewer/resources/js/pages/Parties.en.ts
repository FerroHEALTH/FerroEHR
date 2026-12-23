// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Parties.tsx` in English. */
export const parties = {
    title: 'Parties',
    newParty: 'New party',
    line: 'The demographic parties the CDR holds: persons, organisations, groups, roles and agents. Every read is logged.',
    search: 'Search by name or identifier',
    caption: 'The parties of the CDR, newest first',
    party: 'Party',
    kind: 'Kind',
    identifier: 'Identifier',
    roles: 'Roles',
    relationships: 'Relationships',
    clearFilter: 'Clear filter',
    kinds: {
        PERSON: 'Person',
        ORGANISATION: 'Organisation',
        GROUP: 'Group',
        AGENT: 'Agent',
        ROLE: 'Role',
    } as Record<string, string>,
    open: 'Open party',
    unnamed: 'No name',
    identifierLabel: 'the identifier of {name}',
    revealRefused: 'The CDR did not reveal the identifier.',
    rolesFailed: 'The CDR did not name the roles ({status}).',
    relationshipsFailed: 'The CDR did not count the relationships ({status}).',
    relationshipsLine: 'Care relationships are not counted; the page of a party lists them.',
    none: 'The CDR holds no party yet.',
    noMatch: 'No party matches this search.',
    count: { one: '{count} party', other: '{count} parties' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    parties: 'Parties',
};

declare module '@/lang/compose' {
    interface PageMessages {
        parties: typeof parties;
    }
    interface PageNav {
        parties: string;
    }
}

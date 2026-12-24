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
    unnamed: 'No name of its own',
    grant: 'Grant',
    of: 'of',
    holderHidden: 'You may not see who holds it.',
    archived: 'Archived',
    identifierLabel: 'the identifier of {name}',
    revealRefused: 'The CDR did not reveal the identifier.',
    grants: {
        commit_composition: 'Store documents',
        compose_for: 'Name someone else as the author',
        import_ehr: 'Import a record',
        import_ehr_extract: 'Import part of a record',
        export_ehr_extract: 'Export part of a record',
        federated_person_access: 'Access for the people of a partner',
        federated_organisation_access: 'Access for a partner organisation',
        read_subject_audit: 'Read who opened a record',
        access_service: 'Act as an access service',
        data_origin: 'Be a source of data',
        read_change_feed: 'Read the change feed',
        scim_provision: 'Manage user accounts',
        hold_roles: 'Work with roles',
        hold_scopes: 'Work with access scopes',
        create_at_login: 'Create a person at first sign-in',
        query_system_wide: 'Query every record',
        access_demographic: 'Reach the parties',
        write_care_relationship: 'Write care relationships',
        write_representation: 'Write representations',
        write_access_policy: 'Write the access policy',
    } as Record<string, string>,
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

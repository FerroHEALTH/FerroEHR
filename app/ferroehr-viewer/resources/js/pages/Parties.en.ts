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
    relationshipsFailed: 'The relationships could not be counted ({status}).',
    relationshipsLine: 'Not counted: care relationships, and those only another party holds.',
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
    scopes: 'What it allows',
    of: 'of',
    holderHidden: 'You may not see who holds it.',
    identifierLabel: 'the identifier of {name}',
    revealRefused: 'The CDR did not reveal the identifier.',
    grants: {
        commit_composition: 'Right to store documents',
        compose_for: 'Right to name a colleague as author',
        import_ehr: 'Right to import records',
        import_ehr_extract: 'Right to import parts of records',
        export_ehr_extract: 'Right to export parts of records',
        federated_person_access: 'Access for the staff of a partner',
        federated_organisation_access: 'Access for a partner organisation',
        read_subject_audit: 'Right to see who opened a record',
        access_service: 'Access to records unless the patient objects',
        data_origin: 'Registered source of data',
        read_change_feed: 'Right to receive every change',
        scim_provision: 'Right to manage user accounts',
        hold_roles: 'Roles at sign-in',
        hold_scopes: 'Sign-in rights',
        create_at_login: 'New people at their first sign-in',
        query_system_wide: 'Right to search all records',
        access_demographic: 'Right to see people and organisations',
        write_care_relationship: 'Right to record who treats a patient',
        write_representation: 'Right to record who acts for a patient',
        write_access_policy: 'Right to change the access rules',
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

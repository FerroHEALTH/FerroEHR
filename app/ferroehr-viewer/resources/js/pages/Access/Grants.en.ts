// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Grants.tsx` in English. */
export const grants = {
    grantsTitle: 'Roles and grants',
    grantsLine:
        'What the CDR’s policy parties grant, read through AQL as you. An administrator reads every policy party; anyone else gets an empty list.',
    show: 'Show',
    roles: 'Roles',
    agents: 'System agents',
    filter: 'Filter by party or grant',
    inForce: 'In force',
    inForceOnly: 'Only in force',
    clear: 'Clear filter',
    rolesCaption: 'The roles that hold a grant',
    agentsCaption: 'The system agents and the providers they act for',
    role: 'Role',
    performedBy: 'Performed by',
    grants: 'Grants',
    qualifier: 'Qualifier',
    valid: 'Valid',
    standings: { inForce: 'Yes', planned: 'Not yet', ended: 'Ended', never: 'Not in force' },
    notRead: 'not read',
    agent: 'Agent',
    clientId: 'Client id',
    issuer: 'Token issuer',
    actsFor: 'Acts for',
    noRoles: 'No policy party you may read holds a grant.',
    noAgents: 'No system agent you may read is bound to a client.',
    noMatch: 'Nothing matches this filter.',
    capped: 'The list stops at {count}; the CDR may hold more.',
    linksCapped: 'The page reads {count} links at most, so an agent may act for more providers than it shows.',
    unnamed: 'Not named',
    namesFailed: 'The CDR did not name the parties ({status}).',
    from: 'From {date}',
    until: 'Until {date}',
    range: '{from} to {until}',
    always: 'Always',
    give: 'Give a grant',
    giveRole: 'Give this role',
    giveTitle: 'Give a grant',
    giveLine: 'The CDR writes the role for the party to the access policy, and it applies to the next request.',
    giveTo: 'To',
    giveSearch: 'Search by name or identifier',
    giveRoleLabel: 'Role',
    giveFrom: 'From',
    giveUntil: 'Until',
    giveUntilLine: 'Leave empty for no last day.',
    giveReason: 'Reason',
    giveConfirm: 'Give grant',
    giveCancel: 'Cancel',
    giveToError: 'Choose who the role goes to.',
    giveRoleError: 'Choose a role.',
    giveFromError: 'Choose the first day.',
    giveUntilError: 'The last day comes on or after the first.',
    giveReasonError: 'Write the reason as plain text without double quotes.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    grants: 'Roles and grants',
};

/** What the shell says once after a write of this page. */
export const notices = {
    grantGiven: 'The CDR gave the role.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        grants: typeof grants;
    }
    interface PageNav {
        grants: string;
    }
}

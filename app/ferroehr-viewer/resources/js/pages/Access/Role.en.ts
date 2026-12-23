// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Role.tsx` in English. */
export const role = {
    back: 'Roles and grants',
    roleLine: 'A role in the access policy: what its performer may do.',
    permissions: 'Permissions',
    permission: 'Permission',
    condition: 'Condition',
    noCondition: 'None',
    performer: 'Performed by',
    holder: 'Holder',
    kind: 'Kind',
    since: 'Since',
    policyParty: 'Policy party',
    partyId: 'Party id',
    policyVersion: 'Policy version',
    created: 'Created',
    lastChanged: 'Last changed',
    by: '{at} by {who}',
};

declare module '@/lang/compose' {
    interface PageMessages {
        role: typeof role;
    }
}

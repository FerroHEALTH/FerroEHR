// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, post, read, type Answer } from '../answer.ts';

/** The answer to a register's count or newest commit, by the class the query reads. */
function register(q: string): unknown {
    const name = / ROLE r/.test(q) ? 'professionals' : / GROUP g/.test(q) ? 'careUnits' : 'agents';
    const one = read<Record<string, { count: unknown; newest: unknown }>>('registers.json')[name];
    return q.startsWith('SELECT COUNT') ? one?.count : one?.newest;
}

/** The access policy: the roles and agents that hold grants, one role, the registers, and a role given. */
export const answers: Answer[] = [
    aql(
        'of the roles with a grant',
        (q) => q.startsWith('SELECT DISTINCT r FROM ROLE r CONTAINS CAPABILITY'),
        fixture('grant-roles.json'),
    ),
    aql('of the system agents', (q) => q.startsWith('SELECT DISTINCT a FROM AGENT a'), fixture('grant-agents.json')),
    aql(
        'of whom an agent acts for',
        (q) => q.includes('FROM PARTY_RELATIONSHIP r') && q.includes("'acts_for'"),
        fixture('acts-for.json'),
    ),
    aql(
        'of a register',
        (q) => /^SELECT (COUNT|v\/commit_audit).* (ROLE r|GROUP g|AGENT a)( |$)/.test(q),
        (asked) => json(register(asked.aql?.q ?? '')),
    ),
    // The roles of the invented policy, whose ids open with this.
    get(/openehr\/v1\/demographic\/role\/(3c00cc00-[0-9a-f-]+)/, ({ parts }) => {
        const role = read<{ rows: [{ uid: { value: string } }][] }>('grant-roles.json')
            .rows.map(([one]) => one)
            .find((one) => one.uid.value.startsWith(`${parts[0]}::`));
        return role ? json(role) : json({ message: 'the stub CDR holds no such party' }, 404);
    }),
    get(
        /openehr\/v1\/demographic\/versioned_party\/3c00cc00-[0-9a-f-]+\/revision_history/,
        fixture('role-history.json'),
    ),
    post('openehr/v1/demographic/role', { status: 201 }),
];

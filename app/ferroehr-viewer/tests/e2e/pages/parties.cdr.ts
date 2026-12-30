// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, post, put, read, versionIn, type Answer } from '../answer.ts';
import { asksForPatients } from './patients.cdr.ts';

/** One party of the invented list, as much of it as the stub reads. */
type Party = {
    _type: string;
    uid: { value: string };
    identities: { details: { items?: { value?: { value?: string } }[] } }[];
    details?: unknown;
    relationships?: { target: { id: { value: string } } }[];
};

/** The rows of `rows` the window of `aql` takes, as the CDR pages them. */
function windowed<T>(aql: string, rows: T[]): T[] {
    const [, limit, offset] = / LIMIT (\d+) OFFSET (\d+)$/.exec(aql) ?? [];
    return limit === undefined ? rows : rows.slice(Number(offset), Number(offset) + Number(limit));
}

/** The invented parties a party query keeps: its root class and a name part. */
function partyPage(aql: string, parameters: Record<string, string>) {
    const set = read<{
        columns: unknown[];
        rows: [Party][];
    }>('parties.json');
    // The professionals who sign in, their roles and their grants stand in a file of their own.
    const all = [
        ...set.rows,
        ...Object.values(read<Record<string, Party>>('login-parties.json')).map((one): [Party] => [one]),
    ];
    const root = /CONTAINS (\w+) p|FROM (\w+) p/.exec(aql);
    const kind = root?.[1] ?? root?.[2] ?? 'PARTY';
    const part = (parameters.name0 ?? '').replaceAll('*', '').toLowerCase();
    // A party page names its party, the parties that point to it and those it points to by their ids.
    const ids = Object.entries(parameters)
        .filter(([key]) => key === 'uid' || /^p\d+$/.test(key))
        .map(([, value]) => value.replace('::*', ''));
    if (ids.length > 0 || parameters.party) {
        const named = all.filter(([party]) =>
            parameters.party
                ? (party.relationships ?? []).some((relationship) => relationship.target.id.value === parameters.party)
                : ids.some((id) => party.uid.value.startsWith(`${id}::`)),
        );
        if (parameters.party) {
            if (aql.startsWith('SELECT COUNT')) return { columns: [{ name: '#0' }], rows: [[named.length]] };
            return { columns: set.columns, rows: windowed(aql, named) };
        }
        // The roles a party holds stand in a file of their own.
        const roles = read<Record<string, Party>>('roles.json');
        const held = ids.flatMap((id): [Party][] => (roles[id] ? [[roles[id]]] : []));
        // The access policy names its parties from their own fixture.
        const policy = read<Record<string, { rows: [Party][] }>>('named-parties.json');
        return { columns: set.columns, rows: [...named, ...held, ...ids.flatMap((id) => policy[id]?.rows ?? [])] };
    }
    const rows = all.filter(([party]) => {
        const words = (party.identities[0]?.details.items ?? []).map((item) => item.value?.value ?? '').join(' ');
        const identified = JSON.stringify(party.details ?? {}).includes(`"id":"${parameters.identifier}"`);
        return (
            (kind === 'PARTY' || party._type === kind) &&
            (part === '' || words.toLowerCase().includes(part) || identified)
        );
    });
    if (aql.startsWith('SELECT COUNT')) {
        const narrowed = kind !== 'PARTY' || part !== '';
        return { columns: [{ name: 'count' }], rows: [[narrowed ? rows.length : 1206]] };
    }
    return { columns: set.columns, rows: windowed(aql, rows) };
}

/** The ends of an invented relationship stored on its own. */
type Apart = { source: { id: { value: string } }; target: { id: { value: string } } };

/** The invented role that holds a code its template refuses. */
const REFUSED_ROLE = '1f00aa00-0000-4000-8000-000000000071';

/** The invented party `uid` of `kind`: a role, a party of the list or a carer, or none. */
function demographicParty(kind: string, uid: string): unknown {
    const login = read<Record<string, unknown>>('login-parties.json')[uid];
    if (login) return login;
    if (uid === REFUSED_ROLE) return read<Party>('role-refused.json');
    if (kind === 'role') return read<Record<string, unknown>>('roles.json')[uid];
    const party = read<{ rows: [Party][] }>('parties.json')
        .rows.map(([row]) => row)
        .find((one) => one.uid.value.startsWith(`${uid}::`));
    if (party || !['person', 'group', 'organisation'].includes(kind)) return party;
    // The carers of `care-relationships.json` stand outside the party list.
    const carer = read<Party>(`carer-${kind}.json`);
    return carer.uid.value.startsWith(`${uid}::`) ? carer : undefined;
}

/** The party `uid`, whatever its kind but a role. */
const storedParty = (uid: string) => demographicParty('person', uid) ?? demographicParty('group', uid);

/** The latest version of the party `uid`, as its `VERSIONED_PARTY` answers it, or null. */
function latestVersion(uid: string): unknown {
    const party = storedParty(uid);
    return party
        ? { ...read<Record<string, unknown>>('party-version.json'), uid: (party as Party).uid, data: party }
        : null;
}

/** What a write of a party answers: the invented ward, which the party page then reads. */
const ward = () => demographicParty('group', '1f00aa00-0000-4000-8000-000000000002');

/**
 * The parties of the demographic store (ITS-REST 1.1.0 Demographic API): their list, one with its
 * versions, and the ones the form writes. The roles of the access policy, whose ids open with
 * `3c00cc00-`, are its own page's.
 */
export const answers: Answer[] = [
    aql(
        'of the parties',
        (q) =>
            / (VERSION v CONTAINS|FROM) (PARTY|PERSON|ORGANISATION|GROUP|AGENT|ROLE) p/.test(q) && !asksForPatients(q),
        (asked) => json(partyPage(asked.aql?.q ?? '', asked.aql?.parameters ?? {})),
    ),
    // A coded relationship is stored on its own, so no query rooted at PARTY answers it.
    aql(
        'of the relationships stored on their own of a party',
        (q) => q.includes('FROM PARTY_RELATIONSHIP r') && q.includes('$party'),
        (asked) => {
            const party = asked.aql?.parameters.party;
            const held = read<Apart[]>('relationships-apart.json');
            return json({
                columns: [{ name: '#0', path: 'r' }],
                rows: windowed(
                    asked.aql?.q ?? '',
                    held.filter((one) => one.source.id.value === party || one.target.id.value === party),
                ).map((one) => [one]),
            });
        },
    ),
    // A DISTINCT query serves no care relationship, and the fixture holds none.
    aql(
        'of the relationships stored on their own of the parties of a page',
        (q) => q.startsWith('SELECT DISTINCT r/uid/value, r/'),
        ({ aql: asked }) => {
            const parties = Object.values(asked?.parameters ?? {});
            const end = asked?.q.includes(' r/source/id/value matches ') ? 'source' : 'target';
            const held = read<(Apart & { uid: { value: string } })[]>('relationships-apart.json');
            return json({
                columns: [],
                rows: held
                    .filter((one) => parties.includes(one[end].id.value))
                    .map((one) => [one.uid.value, one[end].id.value]),
            });
        },
    ),
    get(/openehr\/v1\/demographic\/(person|organisation|group|agent|role)\/(?!3c00cc00-)([0-9a-f-]+)/, ({ parts }) => {
        const party = demographicParty(parts[0] ?? '', parts[1] ?? '');
        return party ? json(party) : json({ message: 'the stub CDR holds no such party' }, 404);
    }),
    get(/openehr\/v1\/demographic\/versioned_party\/([0-9a-f-]+)\/version/, ({ parts }) => {
        const version = latestVersion(parts[0] ?? '');
        return version ? json(version) : json({ message: 'the stub CDR holds no such party' }, 404);
    }),
    get(
        /openehr\/v1\/demographic\/versioned_party\/(?!3c00cc00-)[0-9a-f-]+\/revision_history/,
        fixture('party-history.json'),
    ),
    // The person whose name has several parts is not complete, so the form asks for the state.
    get(/openehr\/v1\/demographic\/versioned_party\/(?!3c00cc00-)([0-9a-f-]+)\/version\/.+/, ({ parts }) =>
        versionIn(parts[0] === '1f00aa00-0000-4000-8000-000000000003' ? '553' : '532', storedParty(parts[0] ?? '')),
    ),
    post(/openehr\/v1\/demographic\/(?:person|organisation|group|agent)/, () => json(ward(), 201)),
    put(/openehr\/v1\/demographic\/(?:person|organisation|group|agent|role)\/[0-9a-f-]+/, () => json(ward())),
];

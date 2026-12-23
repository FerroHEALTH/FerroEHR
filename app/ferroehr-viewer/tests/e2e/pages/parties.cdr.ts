// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, post, put, read, type Answer } from '../answer.ts';

/** One party of the invented list, as much of it as the stub reads. */
type Party = {
    _type: string;
    uid: { value: string };
    identities: { details: { items?: { value?: { value?: string } }[] } }[];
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
    const root = /CONTAINS (\w+) p|FROM (\w+) p/.exec(aql);
    const kind = root?.[1] ?? root?.[2] ?? 'PARTY';
    const part = (parameters.name ?? '').replaceAll('*', '').toLowerCase();
    // A party page names its party, the parties that point to it and those it points to by their ids.
    const ids = Object.entries(parameters)
        .filter(([key]) => key === 'uid' || /^p\d+$/.test(key))
        .map(([, value]) => value.replace('::*', ''));
    if (ids.length > 0 || parameters.party) {
        const named = set.rows.filter(([party]) =>
            parameters.party
                ? (party.relationships ?? []).some((relationship) => relationship.target.id.value === parameters.party)
                : ids.some((id) => party.uid.value.startsWith(`${id}::`)),
        );
        if (parameters.party) {
            if (aql.startsWith('SELECT COUNT')) return { columns: [{ name: '#0' }], rows: [[named.length]] };
            return { columns: set.columns, rows: windowed(aql, named) };
        }
        // The access policy names its parties from their own fixture.
        const policy = read<Record<string, { rows: [Party][] }>>('named-parties.json');
        // The patients of the Care tab stand outside the party list.
        const { patients } = read<{ patients: Party[] }>('party-care.json');
        const cared = patients.filter((one) => ids.some((id) => one.uid.value.startsWith(`${id}::`)));
        return {
            columns: set.columns,
            rows: [...named, ...ids.flatMap((id) => policy[id]?.rows ?? []), ...cared.map((one) => [one])],
        };
    }
    const rows = set.rows.filter(([party]) => {
        const words = (party.identities[0]?.details.items ?? []).map((item) => item.value?.value ?? '').join(' ');
        return (kind === 'PARTY' || party._type === kind) && (part === '' || words.toLowerCase().includes(part));
    });
    if (aql.startsWith('SELECT COUNT')) {
        const narrowed = kind !== 'PARTY' || part !== '';
        return { columns: [{ name: 'count' }], rows: [[narrowed ? rows.length : 1206]] };
    }
    return { columns: set.columns, rows };
}

/** The ends of an invented relationship stored on its own. */
type Apart = { source: { id: { value: string } }; target: { id: { value: string } } };

/** The invented party `uid` of `kind`: a role, a party of the list or a carer, or none. */
function demographicParty(kind: string, uid: string): unknown {
    if (kind === 'role') return read<Record<string, unknown>>('roles.json')[uid];
    const party = read<{ rows: [Party][] }>('parties.json')
        .rows.map(([row]) => row)
        .find((one) => one.uid.value.startsWith(`${uid}::`));
    if (party || !['person', 'group', 'organisation'].includes(kind)) return party;
    // The carers of `care-relationships.json` stand outside the party list.
    const carer = read<Party>(`carer-${kind}.json`);
    return carer.uid.value.startsWith(`${uid}::`) ? carer : undefined;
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
        (q) => / (VERSION v CONTAINS|FROM) (PARTY|PERSON|ORGANISATION|GROUP|AGENT|ROLE) p/.test(q),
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
    // Every version a party committed, a former member's among them only when the query names it.
    aql(
        'of the changes a set of parties committed',
        (q) =>
            q.includes('v[ALL_VERSIONS] CONTAINS COMPOSITION c WHERE v/commit_audit/committer/external_ref/id/value'),
        (asked) => {
            const { from = '', until = '', ...committers } = asked.aql?.parameters ?? {};
            const held = read<{ by: string; row: (string | null)[] }[]>('party-commits.json').filter(
                ({ by, row }) =>
                    Object.values(committers).includes(by) &&
                    Date.parse(row[0] ?? '') >= Date.parse(from) &&
                    Date.parse(row[0] ?? '') < Date.parse(until),
            );
            return json({
                columns: ['time', 'committer', 'change', 'ehr', 'version', 'name'].map((name) => ({ name })),
                rows: windowed(
                    asked.aql?.q ?? '',
                    held.map(({ row }) => row),
                ),
            });
        },
    ),
    // A DISTINCT query serves no care relationship; the fixture holds none.
    aql(
        'of the relationships the parties of a page are the source of',
        (q) => q.startsWith('SELECT DISTINCT r/uid/value, r/source/id/value FROM PARTY_RELATIONSHIP r'),
        (asked) => {
            const sources = Object.values(asked.aql?.parameters ?? {});
            const held = read<(Apart & { uid: { value: string } })[]>('relationships-apart.json');
            return json({
                columns: [{ name: '#0' }, { name: '#1' }],
                rows: held
                    .filter((one) => sources.includes(one.source.id.value))
                    .map((one) => [one.uid.value, one.source.id.value]),
            });
        },
    ),
    aql(
        'of the members of a team',
        (q) => q.includes('FROM PARTY_RELATIONSHIP r') && q.includes("'member_of'"),
        (asked) => {
            const team = asked.aql?.parameters.team;
            const { memberships } = read<{ memberships: { target: { id: { value: string } } }[] }>('party-care.json');
            return json({
                columns: [{ name: '#0', path: 'r' }],
                rows: memberships.filter((one) => one.target.id.value === team).map((one) => [one]),
            });
        },
    ),
    get(/openehr\/v1\/demographic\/(person|organisation|group|agent|role)\/(?!3c00cc00-)([0-9a-f-]+)/, ({ parts }) => {
        const party = demographicParty(parts[0] ?? '', parts[1] ?? '');
        return party ? json(party) : json({ message: 'the stub CDR holds no such party' }, 404);
    }),
    get(
        /openehr\/v1\/demographic\/versioned_party\/(?!3c00cc00-)[0-9a-f-]+\/revision_history/,
        fixture('party-history.json'),
    ),
    post(/openehr\/v1\/demographic\/(?:person|organisation|group|agent)/, () => json(ward(), 201)),
    put(/openehr\/v1\/demographic\/(?:person|organisation|group|agent|role)\/[0-9a-f-]+/, () => json(ward())),
];

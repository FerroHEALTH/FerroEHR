// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, json, type Answer } from '../answer.ts';
import { accessLogPage, coded } from './access-log.cdr.ts';

/** The EHRs of the invented patients the review's accesses are about, in turn. */
const REVIEWED = [
    '7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821',
    'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177',
    '0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034',
];

/** An accessor whose name, role and organisation have a real length. */
const LONG_ACCESSOR = {
    _type: 'ACCESSOR',
    kind: coded('openehr_access', 'person', 'person'),
    party: {
        _type: 'PARTY_IDENTIFIED',
        name: 'Dr Alexandria Example-Montgomery van der Sample tot Mockingham Testerveld',
    },
    roles: [coded('local', 'role', 'Physician, Paediatric intensive care and emergency medicine')],
};

/** The entries of the invented review the conditions of `q` keep. */
function reviewed(q: string) {
    const refused = q.includes("code_string = 'refused'");
    const ground = /EXISTS l\/authorisations\[kind\/defining_code\/code_string = '(\w+)'\]\/reason/.exec(q)?.[1];
    return accessLogPage()
        .entries.map((entry, index) => ({
            ...entry,
            accessor: index === 1 ? LONG_ACCESSOR : entry.accessor,
            ehr_id: { _type: 'HIER_OBJECT_ID', value: REVIEWED[index % REVIEWED.length] },
            authorisations:
                entry.authorisations ??
                (entry.accessor.kind.defining_code.code_string === 'datasubject'
                    ? undefined
                    : [
                          {
                              _type: 'ACCESS_AUTHORISATION',
                              kind: coded('openehr_access', 'treatment relationship', 'treatment relationship'),
                          },
                      ]),
        }))
        .filter(
            (entry) =>
                (!refused || entry.outcome.result.defining_code.code_string === 'refused') &&
                (ground === undefined ||
                    entry.authorisations?.some((held) => held.kind.defining_code.code_string === ground)),
        );
}

/** Four rounds of `entries`, each with ids of its own, so a page of 25 has a next one. */
function repeated<T extends { uid: { value: string } }>(entries: T[]): T[] {
    return Array.from({ length: 4 }, (_, round) =>
        entries.map((entry) => ({
            ...entry,
            uid: { ...entry.uid, value: entry.uid.value.replace('9f00', `9f0${round}`) },
        })),
    ).flat();
}

/** The review of every record's accesses, a page at a time. */
export const answers: Answer[] = [
    aql(
        "of every record's access log",
        (q) => q.startsWith('SELECT l FROM ACCESS_LOG_ENTRY l WHERE l/time_recorded/value >= $from'),
        ({ aql: asked, body }) => {
            const { offset, fetch } = JSON.parse(body) as { offset: number; fetch: number };
            const q = asked?.q ?? '';
            const entries = reviewed(q);
            const all = q.includes(' AND l/outcome') || q.includes(' AND EXISTS') ? entries : repeated(entries);
            return json({
                q: '',
                columns: [{ name: '#0', path: 'l' }],
                rows: all.slice(offset, offset + fetch).map((entry) => [entry]),
            });
        },
    ),
];

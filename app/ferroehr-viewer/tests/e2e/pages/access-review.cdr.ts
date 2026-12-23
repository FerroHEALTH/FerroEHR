// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, post, problem, type Answer } from '../answer.ts';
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

/** The review of the invented accesses the search's `outcome` and `justification` keep. */
function accessLogReview(search: URLSearchParams) {
    const refused = search.get('outcome') === 'openehr_access|refused';
    const ground = search.get('justification');
    const entries = accessLogPage()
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
                (ground === null ||
                    entry.authorisations?.some((held) => held.kind.defining_code.code_string === ground)),
        );
    const narrowed = refused || ground !== null;
    return {
        offset: 0,
        fetch: 25,
        entries,
        total: narrowed ? entries.length : 1842,
        counts: { emergency: narrowed ? 0 : 6, refused: refused ? entries.length : narrowed ? 0 : 41 },
    };
}

/** The newest signed checkpoint of the log. */
const CHECKPOINT = {
    _type: 'ACCESS_LOG_CHECKPOINT',
    system_id: 'cdr.example.org',
    sequence: 48213,
    digest: '00',
    algorithm: 'SHA-256',
    time_sealed: { _type: 'DV_DATE_TIME', value: '2026-12-18T00:00:00Z' },
    signer: { _type: 'PARTY_IDENTIFIED', name: 'Example Hospital' },
    proof: 'synthetic-proof',
};

/** The tombstone the erasure `body` asks for leaves, or a refusal without a ground. */
function erased(body: string) {
    const { uid, grounds } = JSON.parse(body) as { uid?: string; grounds?: unknown[] };
    return uid && grounds?.length
        ? json({
              _type: 'ACCESS_LOG_TOMBSTONE',
              uid: { _type: 'HIER_OBJECT_ID', value: uid },
              system_id: 'cdr.example.org',
              time_recorded: { _type: 'DV_DATE_TIME', value: '2026-12-18T09:00:00Z' },
              time_removed: { _type: 'DV_DATE_TIME', value: '2026-12-18T10:00:00Z' },
              grounds,
          })
        : problem({ status: 400, title: 'Bad Request' });
}

/** The review of every record's accesses, the check of the log's chain, its checkpoints and an erasure. */
export const answers: Answer[] = [
    get('extensions/v1/admin/access-log', ({ search }) => json(accessLogReview(search))),
    post(
        'extensions/v1/admin/access-log/verify',
        json({
            intact: true,
            checkpoint: { sequence: 48213, digest: '00', time_sealed: '2026-12-18T00:00:00Z' },
            findings: [],
            chain: [],
            imported: [],
        }),
    ),
    get('extensions/v1/admin/access-log/checkpoint', json(CHECKPOINT)),
    post('extensions/v1/admin/access-log/checkpoint', json(CHECKPOINT)),
    post('extensions/v1/admin/access-log/erase', ({ body }) => erased(body)),
];

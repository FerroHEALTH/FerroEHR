// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, read, type Answer } from '../answer.ts';

/** The invented status change, the one contribution that commits no composition. */
const STATUS_CHANGE = 'f4d8a0b1-2c3d-4e5f-8a9b-0c1d2e3f02ac';

/** The invented contributions, newest first: hours before now, committer and change type. */
const CONTRIBUTED: [number, string, string][] = [
    [2, 'Sam Example', 'creation'],
    [3, 'City Lab', 'modification'],
    [5, 'Lee Sample', 'creation'],
    [16, 'Lee Sample', 'creation'],
    [27, 'Dr Pat Example', 'amendment'],
    [40, 'Dr Pat Example', 'modification'],
    [42, 'Dr Pat Example', 'creation'],
    [44, 'Radiology', 'creation'],
    [45, 'City Lab', 'creation'],
    [400, 'Sam Example', 'modification'],
];

/** The uid of the invented contribution at `index`. */
const uidOf = (index: number) =>
    index === CONTRIBUTED.length - 1 ? STATUS_CHANGE : `${String(index).padStart(8, '0')}-4a5b-4c6d-8e7f-90a1b2c3a4b1`;

/** The rows of the invented contributions, dated back from now so the window always holds them. */
function committed() {
    const now = Date.now();
    return {
        columns: ['time', 'uid', 'by', 'change'].map((name) => ({ name })),
        rows: CONTRIBUTED.map(([hours, name, change], index) => [
            uidOf(index),
            new Date(now - hours * 3_600_000).toISOString(),
            { _type: 'PARTY_IDENTIFIED', name },
            change,
        ]),
    };
}

/** The invented contribution `uid`, with its own change type in its audit. */
function contribution(uid: string | undefined) {
    const file = uid === STATUS_CHANGE ? 'contribution-status.json' : 'contribution-composition.json';
    const value = CONTRIBUTED.find((_, index) => uidOf(index) === uid)?.[2] ?? 'creation';
    return { ...read<object>(file), audit: { _type: 'AUDIT_DETAILS', change_type: { _type: 'DV_CODED_TEXT', value } } };
}

/** A record's contributions, one of them, and the names of the compositions they committed. */
export const answers: Answer[] = [
    aql(
        'of the versions committed in the window',
        (q) => q.startsWith('SELECT v/contribution/id/value, v/commit_audit'),
        () => json(committed()),
    ),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/contribution\/(.+)/, ({ parts }) => json(contribution(parts[0]))),
    aql(
        'of the names a contribution committed',
        (q) => q.startsWith('SELECT v/uid/value, c/name/value FROM') && q.includes('$from'),
        fixture('contribution-names.json'),
    ),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, get, json, type Answer } from '../answer.ts';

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

/** The change type codes of the openEHR terminology, by rubric. */
const CHANGE_CODES: Record<string, string> = { creation: '249', amendment: '250', modification: '251' };

/** The list page of the invented contributions, dated back from now so the window always holds them. */
function contributionPage() {
    const now = Date.now();
    const rows = CONTRIBUTED.map(([hours, committer, rubric], index) => ({
        uid:
            index === CONTRIBUTED.length - 1
                ? STATUS_CHANGE
                : `${String(index).padStart(8, '0')}-4a5b-4c6d-8e7f-90a1b2c3a4b1`,
        time_committed: new Date(now - hours * 3_600_000).toISOString(),
        committer,
        inserted_by_person: false,
        change_type: CHANGE_CODES[rubric] ?? '253',
        change_type_rubric: rubric,
    }));
    return { rows, total: rows.length };
}

/** A record's contributions, one of them, and the names of the compositions they committed. */
export const answers: Answer[] = [
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/contribution/, () => json(contributionPage())),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/contribution\/(.+)/, ({ parts }) =>
        fixture(parts[0] === STATUS_CHANGE ? 'contribution-status.json' : 'contribution-composition.json'),
    ),
    aql(
        'of the names a contribution committed',
        (q) => q.startsWith('SELECT v/uid/value, c/name/value FROM'),
        fixture('contribution-names.json'),
    ),
];

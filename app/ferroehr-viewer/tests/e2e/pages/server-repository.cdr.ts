// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, post, type Answer, type Reply } from '../answer.ts';

/** What the CDR streams of a dump or a load that finished: one step of its progress and its last line. */
function finished(reports: object[]): Reply {
    const lines = [
        { type: 'progress', ehrs: 1200, ehrs_total: 4096, parties: 0 },
        { type: 'summary', ehrs: 4096, parties: 4100, reports, elapsed_ms: 913000 },
    ];
    return { type: 'application/x-ndjson', body: lines.map((line) => `${JSON.stringify(line)}\n`).join('') };
}

/** What the repository page reads, the redacted configuration and two admin reports, and its dump and load. */
export const answers: Answer[] = [
    get('extensions/v1/admin/config', fixture('admin-config.json')),
    get('extensions/v1/admin/report/contribution/count', fixture('report-contributions.json')),
    get('extensions/v1/admin/report/composition_version/count', fixture('report-composition-versions.json')),
    post('extensions/v1/admin/dump', finished([])),
    post(
        'extensions/v1/admin/load',
        finished([
            {
                entity_type: 'EHR',
                entity_id: '7d44b88c-4199-4bad-97dc-d78268e01398',
                dump_status: false,
                error: 'an EHR with this id already exists',
            },
            {
                entity_type: 'EHR',
                entity_id: '0b1f6c52-8d3e-4e7a-9c40-5a2d7e91b6f3',
                dump_status: false,
                error: 'the version payload versions/0b1f6c52-8d3e-4e7a-9c40-5a2d7e91b6f3-1.xml does not read as canonical XML',
            },
        ]),
    ),
];

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, post, type Answer, type Asked, type Reply } from '../answer.ts';

const NDJSON = 'application/x-ndjson';

/** One line of a stream. */
const line = (value: object) => `${JSON.stringify(value)}\n`;

/** How far the CDR is with a dump or a load. */
const progress = line({ type: 'progress', ehrs: 1200, ehrs_total: 4096, parties: 0 });

/** The last line of a dump or a load that finished. */
const summary = (reports: object[]) =>
    line({ type: 'summary', ehrs: 4096, parties: 4100, reports, elapsed_ms: 913000 });

/** What the CDR streams of a dump or a load that finished: one step of its progress and its last line. */
const finished = (reports: object[]): Reply => ({ type: NDJSON, body: progress + summary(reports) });

/** The dumps at work, by their location, each with what lets it finish. */
const atWork = new Map<string, () => void>();

/** A dump to a location that begins with `held-` stays at work until the test posts that location to `/stub/finish`. */
function dump({ body }: Asked): Reply {
    const { file_sys_loc: location } = JSON.parse(body) as { file_sys_loc: string };
    if (!location.startsWith('/srv/ferroehr/held-')) return finished([]);
    const rest = new Promise<string>((resolve) => atWork.set(location, () => resolve(summary([]))));
    return { type: NDJSON, body: progress, rest };
}

/** Lets the dump at work to the posted location finish. */
function finish({ body }: Asked): Reply {
    const go = atWork.get(body);
    if (go === undefined) return json({ message: 'no dump is at work to this location' }, 404);
    atWork.delete(body);
    go();
    return done;
}

/** What the repository page reads, the redacted configuration and two admin reports, and its dump and load. */
export const answers: Answer[] = [
    get('extensions/v1/admin/config', fixture('admin-config.json')),
    get('extensions/v1/admin/report/contribution/count', fixture('report-contributions.json')),
    get('extensions/v1/admin/report/composition_version/count', fixture('report-composition-versions.json')),
    post('extensions/v1/admin/dump', dump),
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
            {
                entity_type: 'EHR',
                entity_id: '5c1d9a40-2f6b-4d1e-8b7a-9e3f0c6d2a18',
                dump_status: true,
                error: 'loaded, but it names parties that neither the archive nor this repository holds: 1f00aa00-0000-4000-8000-000000000003',
            },
        ]),
    ),
];

/** What the test asks of the stub itself. */
export const controls: Answer[] = [post('/stub/finish', finish)];

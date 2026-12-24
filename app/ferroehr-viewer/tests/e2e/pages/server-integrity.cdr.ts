// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, json, post, type Answer, type Asked, type Reply } from '../answer.ts';

/** One line of the sweep's stream. */
const line = (value: object) => `${JSON.stringify(value)}\n`;

/** What the sweep says first: a mismatch and how far it is. */
const begun =
    line({
        type: 'mismatch',
        vo_id: '8849182c-82ad-4088-a07f-48ead4180515',
        sys_version: 2,
        kind: 'COMPOSITION',
        defect: 'content_differs',
    }) +
    line({
        type: 'progress',
        versions_checked: 48500,
        versions_with_body: 48498,
        versions_without_body: 2,
        mismatch_count: 1,
    });

/** What it says at its end. */
const summary = line({
    type: 'summary',
    versions_checked: 1203962,
    versions_with_body: 1203960,
    versions_without_body: 2,
    mismatch_count: 1,
    elapsed_ms: 2460000,
});

/** The sweeps over one EHR at work, by its id, each with what ends its answer. */
const atWork = new Map<string, (rest: string) => void>();

/** The sweep over everything runs to its end; one over an EHR waits until the test ends it. */
function verify({ search }: Asked): Reply {
    const type = 'application/x-ndjson';
    const ehr = search.get('ehr_id');
    if (ehr === null) return { type, body: begun + summary };
    return { type, body: begun, rest: new Promise((resolve) => atWork.set(ehr, resolve)) };
}

/** Cuts the sweep over the posted EHR off before its last line. */
function cut({ body }: Asked): Reply {
    const end = atWork.get(body);
    if (end === undefined) return json({ message: 'no sweep is at work over this EHR' }, 404);
    atWork.delete(body);
    end('');
    return done;
}

/** The sweep over the stored versions. */
export const answers: Answer[] = [
    post('extensions/v1/admin/integrity/verify', verify),
    post('/stub/integrity/cut', cut),
];

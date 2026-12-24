// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, json, problem, put, type Answer, type Asked, type Reply } from '../answer.ts';

/** A write of a register: refused over an old version, and refused as the CDR refuses a delay without a limit. */
function replaced({ ifMatch, body }: Asked): Reply {
    if (ifMatch !== '"1"') {
        return problem({ status: 412, title: 'Precondition Failed', detail: 'the register is at version 1' });
    }
    const document = JSON.parse(body) as { enabled?: boolean; max_delay?: string | null };
    if (document.enabled && !document.max_delay) {
        return problem({
            status: 400,
            title: 'Bad Request',
            detail: 'access-delay max_delay must be a whole number of hours from "1h" to "8784h", got nothing',
        });
    }
    return json({ version: 2, committer: 'Example administrator', committed_at: '2026-12-18T09:00:00Z', document });
}

/** The two policy registers, each with every version, and their replacement. */
export const answers: Answer[] = ['audit-categories', 'access-delay'].flatMap((register) => [
    get(`extensions/v1/admin/registers/${register}/history`, fixture(`register-${register}.json`)),
    put(`extensions/v1/admin/registers/${register}`, replaced),
]);

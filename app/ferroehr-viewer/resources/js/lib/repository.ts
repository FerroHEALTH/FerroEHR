// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Part } from '@/types/view';

/** One EHR or party a dump or a load reports (`cdr::repository::Failed`). */
export type LeftOut = { kind: string; id: string; taken: boolean; error: string | null };

/** What the dialog of a dump asks; a load asks the location alone. */
export type DumpFields = { location: string; format: string; compression: string };

/** Asks the CDR to dump the repository to, or load it from, its own file system, and answers what it left out. */
export async function moveRepository(
    way: 'dump' | 'load',
    fields: Readonly<Partial<DumpFields>>,
): Promise<Part<LeftOut[]>> {
    try {
        const answer = await fetch(`/server/repository/${way}`, {
            method: 'POST',
            credentials: 'same-origin',
            cache: 'no-store',
            headers: { Accept: 'application/json', 'Content-Type': 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: JSON.stringify(fields),
        });
        if (!answer.ok) return { state: 'failed', failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as Part<LeftOut[]>;
    } catch {
        return { state: 'failed', failure: { kind: 'unreachable', status: null } };
    }
}

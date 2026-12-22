// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { AqlChecked } from '@/types/view';

/** The check of `aql` with the CDR's own parser, or null when the check did not answer. */
export async function checkAql(aql: string, signal: AbortSignal): Promise<AqlChecked | null> {
    try {
        const answer = await fetch('/queries/aql/check', {
            method: 'POST',
            credentials: 'same-origin',
            signal,
            headers: { Accept: 'application/json', 'Content-Type': 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: JSON.stringify({ aql }),
        });
        if (!answer.ok) return null;
        return (await answer.json()) as AqlChecked;
    } catch {
        // An aborted check is replaced by the next one, and the page keeps the last answer.
        return null;
    }
}

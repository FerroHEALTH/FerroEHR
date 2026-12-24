// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Part } from '@/types/view';

/**
 * Reads `lines`, one JSON object each, as they arrive, and answers the step that ended the work:
 * the first one `goesOn` answers false for. A stream that ends without one answers null, since
 * nobody knows then how the work ended.
 */
export async function lastStep<S>(
    lines: ReadableStream<Uint8Array>,
    goesOn: (step: S) => boolean,
): Promise<S | null> {
    const reader = lines.getReader();
    const decoder = new TextDecoder();
    let held = '';
    for (;;) {
        const { done, value } = await reader.read();
        if (done) return null;
        held += decoder.decode(value, { stream: true });
        const whole = held.split('\n');
        held = whole.pop() ?? '';
        for (const line of whole) {
            const step = JSON.parse(line) as S;
            if (!goesOn(step)) return step;
        }
    }
}

/**
 * Posts `fields` to `path`, whose answer is the CDR's work as it runs (`http::steps`), and answers
 * the step that ended it, or null when nobody knows how it ended. Aborting `signal` drops the answer.
 */
export async function postForSteps<S>(
    path: string,
    fields: object,
    goesOn: (step: S) => boolean,
    signal?: AbortSignal,
): Promise<Part<S | null>> {
    try {
        const answer = await fetch(path, {
            method: 'POST',
            credentials: 'same-origin',
            cache: 'no-store',
            headers: {
                Accept: 'application/json, application/x-ndjson',
                'Content-Type': 'application/json',
                'X-CSRF-TOKEN': csrfToken(),
            },
            body: JSON.stringify(fields),
            ...(signal === undefined ? {} : { signal }),
        });
        if (!answer.ok) return { state: 'failed', failure: { kind: 'refused', status: answer.status } };
        return { state: 'read', value: answer.body === null ? null : await lastStep(answer.body, goesOn) };
    } catch {
        return { state: 'read', value: null };
    }
}

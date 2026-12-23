// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Part } from '@/types/view';

/** One EHR or party a dump or a load reports (`cdr::repository::Failed`). */
export type LeftOut = { kind: string; id: string; taken: boolean; error: string | null };

/** What the dialog of a dump asks; a load asks the location alone. */
export type DumpFields = { location: string; format: string; compression: string };

/** How far the CDR is; the EHRs there are, when it knows. */
export type Progress = { ehrs: number; ehrsTotal: number | null; parties: number };

/** One line of the viewer's answer (`cdr::repository::Step`); every line but a running one ends the work. */
type Step = ({ state: 'running' } & Progress) | Part<LeftOut[]>;

/** The work whose answer ended before it said how the work did. */
const UNKNOWN: Part<LeftOut[]> = { state: 'failed', failure: { kind: 'unreachable', status: null } };

/**
 * Reads `lines`, one JSON object each, as they arrive: tells `onProgress` each running step and
 * answers the one that ended the work. A stream that ends without one is unknown, never a success.
 */
export async function lastStep(
    lines: ReadableStream<Uint8Array>,
    onProgress: (progress: Progress) => void,
): Promise<Part<LeftOut[]>> {
    const reader = lines.getReader();
    const decoder = new TextDecoder();
    let held = '';
    for (;;) {
        const { done, value } = await reader.read();
        if (done) return UNKNOWN;
        held += decoder.decode(value, { stream: true });
        const whole = held.split('\n');
        held = whole.pop() ?? '';
        for (const line of whole) {
            const step = JSON.parse(line) as Step;
            if (step.state !== 'running') return step;
            onProgress({ ehrs: step.ehrs, ehrsTotal: step.ehrsTotal, parties: step.parties });
        }
    }
}

/**
 * Asks the CDR to dump the repository to, or load it from, its own file system, tells `onProgress`
 * how far it is and answers what it left out.
 */
export async function moveRepository(
    way: 'dump' | 'load',
    fields: Readonly<Partial<DumpFields>>,
    onProgress: (progress: Progress) => void,
): Promise<Part<LeftOut[]>> {
    try {
        const answer = await fetch(`/server/repository/${way}`, {
            method: 'POST',
            credentials: 'same-origin',
            cache: 'no-store',
            headers: {
                Accept: 'application/json, application/x-ndjson',
                'Content-Type': 'application/json',
                'X-CSRF-TOKEN': csrfToken(),
            },
            body: JSON.stringify(fields),
        });
        if (!answer.ok) return { state: 'failed', failure: { kind: 'refused', status: answer.status } };
        return answer.body === null ? UNKNOWN : await lastStep(answer.body, onProgress);
    } catch {
        return UNKNOWN;
    }
}

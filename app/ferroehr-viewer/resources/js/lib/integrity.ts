// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { postForSteps } from '@/lib/steps';
import type { Failure } from '@/types/view';

/** One version whose two copies disagree (`cdr::integrity::Mismatch`). */
export type Mismatch = { object: string; version: number; kind: string; defect: string };

/** The counts of a sweep that reached its end (`cdr::integrity::Report`). */
export type Report = { checked: number; withBody: number; mismatchCount: number; elapsedMs: number };

/** One line of the viewer's answer (`cdr::integrity::Step`); the last three end the sweep. */
type Step =
    | { state: 'running'; checked: number; mismatchCount: number }
    | { state: 'mismatch'; found: Mismatch }
    | { state: 'read'; value: Report }
    | { state: 'failed'; failure: Failure }
    | { state: 'stopped' };

/** How many mismatches the page keeps; it counts them all, and the CDR logs each one. */
export const KEPT = 200;

/**
 * A sweep as the page draws it: how far it came, the first mismatches, and how it ended. `stopped` is
 * a sweep that did not reach its end, so it says nothing of the versions after `checked`.
 */
export type Sweep = {
    checked: number;
    mismatchCount: number;
    mismatches: readonly Mismatch[];
    end: 'running' | 'stopped' | { report: Report } | { failure: Failure };
};

/** A sweep that has said nothing yet. */
export const BEGUN: Sweep = { checked: 0, mismatchCount: 0, mismatches: [], end: 'running' };

/** `sweep` after one more `step`, and `stopped` after an answer that ended without its last step. */
export function after(sweep: Sweep, step: Step | null): Sweep {
    if (step === null || step.state === 'stopped') return { ...sweep, end: 'stopped' };
    switch (step.state) {
        case 'running':
            return {
                ...sweep,
                checked: step.checked,
                mismatchCount: Math.max(step.mismatchCount, sweep.mismatchCount),
            };
        case 'mismatch':
            return {
                ...sweep,
                mismatchCount: sweep.mismatchCount + 1,
                mismatches:
                    sweep.mismatches.length < KEPT ? [...sweep.mismatches, step.found] : sweep.mismatches,
            };
        case 'read':
            return {
                ...sweep,
                checked: step.value.checked,
                mismatchCount: step.value.mismatchCount,
                end: { report: step.value },
            };
        case 'failed':
            return { ...sweep, end: { failure: step.failure } };
    }
}

/**
 * Runs the CDR's sweep over every stored version, or over the EHR `ehr`, and tells `onSweep` how it
 * stands after each step. Answers false for an `ehr` the viewer does not take as an EHR id. Aborting
 * `signal` ends the sweep, which the CDR runs for as long as somebody reads it.
 */
export async function runSweep(
    ehr: string,
    onSweep: (sweep: Sweep) => void,
    signal: AbortSignal,
): Promise<boolean> {
    let sweep = BEGUN;
    const show = (step: Step | null) => {
        sweep = after(sweep, step);
        onSweep(sweep);
    };
    onSweep(sweep);
    const last = await postForSteps<Step>(
        '/server/integrity',
        { ehr },
        (step) => {
            if (step.state !== 'running' && step.state !== 'mismatch') return false;
            show(step);
            return true;
        },
        signal,
    );
    if (last.state === 'failed') {
        if (last.failure.status === 422) return false;
        show({ state: 'failed', failure: last.failure });
        return true;
    }
    show(last.value);
    return true;
}

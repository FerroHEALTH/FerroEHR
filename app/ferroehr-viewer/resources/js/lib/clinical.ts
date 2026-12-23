// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { WriteMagnitude } from '@/lib/magnitude';
import { endOf, readRecorded } from '@/lib/recorded';
import { useRecorded } from '@/lib/use-recorded';
import type { Order, Problem } from '@/types/view';

/** The onset of a problem after "Since", written as a partial date. */
export function useOnset(): (value: string) => string {
    const t = useViewerMessages().summary;
    const { day } = useRecorded();
    return (value) => (readRecorded(value) ? fill(t.since, { date: day(value) }) : day(value));
}

/** Whether a problem is active: no date of resolution is recorded for it. */
export function isActiveProblem(problem: Problem): boolean {
    return problem.resolved === null;
}

/**
 * Whether an order is active at `now`: it has no stop, its stop is still ahead, or its stop is no
 * readable time, which ends nothing.
 */
export function isActiveOrder(order: Order, now: string): boolean {
    const stop = order.stop === null ? null : readRecorded(order.stop);
    return stop === null || endOf(stop) > Date.parse(now);
}

/** Which side of its normal range a value lies on, or `null` when it is normal or not said. */
export type Flag = 'high' | 'low' | null;

/**
 * The flag of a value from the normal status it carries (the openEHR normal statuses `HHH`, `HH`,
 * `H`, `N`, `L`, `LL` and `LLL`, RM 1.2.0 `DV_ORDERED.normal_status`), or, when it carries none, from
 * the normal range it carries (`DV_ORDERED.normal_range`). A bound (`DV_QUANTIFIED.magnitude_status`)
 * flags a value only when all it can be lies outside the range.
 */
export function flagOf(
    reading: Readonly<{
        value: string | null;
        status: string | null;
        bound?: string | null;
        low?: string | null;
        high?: string | null;
    }>,
): Flag {
    if (reading.status !== null) {
        if (/^H{1,3}$/.test(reading.status)) return 'high';
        if (/^L{1,3}$/.test(reading.status)) return 'low';
        return null;
    }
    const value = Number(reading.value);
    if (reading.value === null || !Number.isFinite(value)) return null;
    const bound = reading.bound ?? '=';
    const high = reading.high != null ? Number(reading.high) : Infinity;
    const low = reading.low != null ? Number(reading.low) : -Infinity;
    if (!bound.startsWith('<') && (value > high || (bound === '>' && value === high))) return 'high';
    if (!bound.startsWith('>') && (value < low || (bound === '<' && value === low))) return 'low';
    return null;
}

/** A value as a query of the record reads it: its magnitude with its bound, or its text. */
export type Recorded = Readonly<{
    value: string | null;
    bound?: string | null;
    over?: string | null;
    text?: string | null;
    precision?: number | null;
}>;

/**
 * `recorded` as a page writes it, without its units: the bound before the magnitude ("< 5",
 * `DV_QUANTIFIED.magnitude_status`), a proportion as a fraction, or the text of a value that is no
 * number. `write` writes a magnitude in the page's language with the decimals it was stated in.
 */
export function writtenValue(recorded: Recorded, write: WriteMagnitude): string {
    const magnitude = (text: string) =>
        Number.isFinite(Number(text)) ? write(Number(text), recorded.precision ?? null) : text;
    if (recorded.value === null) return recorded.text ?? '';
    return [
        recorded.bound && recorded.bound !== '=' ? `${recorded.bound} ` : '',
        magnitude(recorded.value),
        recorded.over ? `/${magnitude(recorded.over)}` : '',
    ].join('');
}

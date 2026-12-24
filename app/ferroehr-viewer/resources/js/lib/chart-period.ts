// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The periods a chart over time can open on, in days, shortest first. */
const DAYS = [7, 30, 90, 365] as const;

/** A period of a chart, in days back from its newest point, or `all` of its points. */
export type Period = (typeof DAYS)[number] | 'all';

/** How many of the latest points a chart opens on at least. */
const LATEST = 5;

const DAY = 86_400_000;

/** The points of `moments`, oldest first, that lie in `period`. */
export function inPeriod(moments: readonly number[], period: Period): number {
    const newest = moments.at(-1);
    if (period === 'all' || newest === undefined) return moments.length;
    return moments.filter((at) => at >= newest - period * DAY).length;
}

/**
 * The periods worth a choice for points at `moments`, oldest first, and the one to open on. No
 * specification governs this: our own design, so that a point of weeks ago does not press the latest
 * ones together. A period is offered when it holds two points or more and differs from the ones
 * before it; the chart opens on the shortest that holds the five latest.
 */
export function periodsOf(moments: readonly number[]): { offered: Period[]; opening: Period } {
    const offered: Period[] = [];
    let held = 1;
    for (const period of [...DAYS, 'all'] as const) {
        const count = inPeriod(moments, period);
        if (count <= held) continue;
        // The whole says so by its name, and not by the length that happens to hold it.
        const whole = count === moments.length;
        offered.push(whole ? 'all' : period);
        if (whole) break;
        held = count;
    }
    const opening = offered.find((period) => inPeriod(moments, period) >= Math.min(LATEST, moments.length)) ?? 'all';
    return { offered, opening };
}

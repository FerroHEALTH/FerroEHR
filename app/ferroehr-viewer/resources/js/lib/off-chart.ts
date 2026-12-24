// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { placeOf } from '@/lib/recorded';

/** Why a chart cannot draw a value: it is no number, sums up an interval, is in another unit, or has no complete time. */
export type OffChart = 'number' | 'interval' | 'unit' | 'time';

/** Every reason, in the order the line under a chart names them. */
export const OFF_CHART: readonly OffChart[] = ['time', 'unit', 'interval', 'number'];

/** What of a recorded value decides whether a chart can draw it. */
type Charted = {
    value: string | null;
    over: string | null;
    units: string | null;
    summarised: object | null;
    time: string | null;
};

/**
 * Why a chart in `units` leaves `row` to the table, or null when it draws it: 4 mmol/L is no 4 mg/L, a
 * mean over a day is no moment, and neither is "May 2026".
 */
export function offChart(row: Charted, units: string | null): OffChart | null {
    if (row.value === null || row.over !== null || !Number.isFinite(Number(row.value))) return 'number';
    if (row.summarised !== null) return 'interval';
    if (row.units !== units) return 'unit';
    return row.time === null || placeOf(row.time) === null ? 'time' : null;
}

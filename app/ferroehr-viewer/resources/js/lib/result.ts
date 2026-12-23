// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ChartPoint } from '@ferrohealth/ui';

import { isDay, orderOf, placeOf, readRecorded } from '@/lib/recorded';
import type { StoredRan } from '@/types/view';

/**
 * The chart of a result over time: up to five numeric columns against the column `x` of times, oldest
 * first; the recorded time of each point by its place, and how many rows have none.
 */
export type ResultChart = {
    x: string;
    series: string[];
    points: ChartPoint[];
    recorded: ReadonlyMap<string, string>;
    unplaced: number;
};

/**
 * The chart `ran` draws, or null: one column whose every value is a recorded time and at least one
 * whose every value is a number, with two rows or more that have a place. In a column of days each
 * stands at its day; beside times, a day or a month is a span and has no place.
 */
export function chartOf(ran: StoredRan): ResultChart | null {
    if (ran.rows.length < 2) return null;
    const every = (column: number, test: (value: unknown) => boolean) => ran.rows.every((row) => test(row[column]));
    const readable = (value: unknown) => typeof value === 'string' && readRecorded(value) !== null;
    // Four digits alone read as a year, and are as likely a code, so one value has to be a day or a time.
    const placeable = (value: unknown) => isDay(String(value)) || placeOf(String(value)) !== null;
    const at = ran.columns.findIndex(
        (_, column) => every(column, readable) && ran.rows.some((row) => placeable(row[column])),
    );
    if (at < 0) return null;
    const numeric = ran.columns
        .map((name, column) => ({ name, column }))
        .filter(({ column }) => column !== at && every(column, (value) => typeof value === 'number'))
        .slice(0, 5);
    if (numeric.length === 0) return null;
    const x = ran.columns[at] ?? '';
    const days = every(at, (value) => isDay(String(value)));
    const placed = ran.rows.flatMap((row) => {
        const text = String(row[at]);
        const read = readRecorded(text);
        const place = days && read !== null ? orderOf(read) : placeOf(text);
        return place === null ? [] : [{ place, text, row }];
    });
    if (placed.length < 2) return null;
    placed.sort((a, b) => a.place - b.place);
    const recorded = new Map<string, string>();
    const points = placed.map(({ place, text, row }) => {
        const when = new Date(place).toISOString();
        recorded.set(when, text);
        const point: ChartPoint = { [x]: when };
        for (const { name, column } of numeric) point[name] = row[column] as number;
        return point;
    });
    return { x, series: numeric.map(({ name }) => name), points, recorded, unplaced: ran.rows.length - placed.length };
}

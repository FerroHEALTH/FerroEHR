// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ChartPoint } from '@ferrohealth/ui';

import { BOUND, FUNCTION, UNIT } from '@/lib/build';
import { isDay, orderOf, placeOf, readRecorded } from '@/lib/recorded';
import type { StoredRan } from '@/types/view';

/**
 * The chart of a result over time: up to five numeric columns against the column `x` of times, oldest
 * first; the recorded time of each point by its place, and how many rows have none. A value's
 * bound and unit stand in its point under the names of their `_bound` and `_unit` columns. What an
 * interval made of a value, such as a mean, is left out by its `_function` column, and counted.
 */
export type ResultChart = {
    x: string;
    series: string[];
    points: ChartPoint[];
    recorded: ReadonlyMap<string, string>;
    unplaced: number;
    summed: number;
};

/**
 * The chart `ran` draws, or null: one column whose every value is a recorded time and at least one
 * whose every value is a number or absent, with two rows or more that have a place. In a column of days
 * each stands at its day; beside times, a day or a month is a span and has no place. A column whose
 * `_unit` column holds more than one unit is not drawn, since its numbers share no scale.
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
        .filter(
            ({ column }) =>
                column !== at &&
                every(column, (value) => value === null || typeof value === 'number') &&
                ran.rows.some((row) => row[column] !== null),
        )
        .filter(({ name, column }) => {
            const measured = ran.rows.filter((row) => row[column] !== null);
            return new Set(measured.map((row) => row[ran.columns.indexOf(name + UNIT)])).size === 1;
        })
        .slice(0, 5);
    if (numeric.length === 0) return null;
    const x = ran.columns[at] ?? '';
    // Two columns can have one name, and each is a series of its own.
    const keys = new Map<number, string>();
    for (const { name, column } of numeric) {
        const taken = new Set([x, ...keys.values()]);
        let key = name;
        for (let index = 2; taken.has(key); index++) key = `${name} (${String(index)})`;
        keys.set(column, key);
    }
    const beside = (row: readonly unknown[], name: string) => row[ran.columns.indexOf(name)] ?? null;
    const actual = (row: readonly unknown[], name: string) => (beside(row, name + FUNCTION) ?? 'actual') === 'actual';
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
    let summed = 0;
    const drawn = placed.map(({ place, text, row }) => {
        const when = new Date(place).toISOString();
        recorded.set(when, text);
        const point: ChartPoint = { [x]: when };
        for (const { name, column } of numeric) {
            if (row[column] === null) continue;
            if (!actual(row, name)) {
                summed += 1;
                continue;
            }
            const key = keys.get(column) ?? name;
            point[key] = row[column] as number;
            for (const part of [BOUND, UNIT]) {
                const text = beside(row, name + part);
                if (typeof text === 'string') point[key + part] = text;
            }
        }
        return point;
    });
    // A row without a value to draw would break the line, and leave a value between two of them unseen.
    const points = drawn.filter((point) => Object.keys(point).length > 1);
    if (points.length < 2) return null;
    return { x, series: [...keys.values()], points, recorded, unplaced: ran.rows.length - placed.length, summed };
}

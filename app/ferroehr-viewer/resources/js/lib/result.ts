// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ChartPoint } from '@ferrohealth/ui';

import { BOUND, FUNCTION, UNIT } from '@/lib/build';
import type { StoredRan } from '@/types/view';

/** An RFC 3339 instant or a calendar day, as AQL answers a date-time or a date. */
const INSTANT = /^\d{4}-\d{2}-\d{2}(T[\d:.]+(Z|[+-]\d{2}:\d{2})?)?$/;

/**
 * The chart of a result over time: the column of instants, up to five numeric columns, oldest first,
 * and how many values it leaves out for the bound their `_bound` column holds or for what an interval
 * made of them, such as a mean, by their `_function` column.
 */
export type ResultChart = { x: string; series: string[]; points: ChartPoint[]; bounded: number };

/**
 * The chart `ran` draws, or null: one column whose every value is an instant and at least one whose
 * every value is a number or absent, with two rows or more. A column whose `_unit` column holds more than one
 * unit is not drawn, since its numbers share no scale.
 */
export function chartOf(ran: StoredRan): ResultChart | null {
    if (ran.rows.length < 2) return null;
    const every = (column: number, test: (value: unknown) => boolean) => ran.rows.every((row) => test(row[column]));
    const at = ran.columns.findIndex((_, column) =>
        every(column, (value) => typeof value === 'string' && INSTANT.test(value)),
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
    const measured = (row: readonly unknown[], name: string) =>
        (row[ran.columns.indexOf(name + BOUND)] ?? '=') === '=' &&
        (row[ran.columns.indexOf(name + FUNCTION)] ?? 'actual') === 'actual';
    let bounded = 0;
    const points = ran.rows
        .map((row) => {
            const point: ChartPoint = { [x]: String(row[at]) };
            for (const { name, column } of numeric) {
                if (row[column] === null) continue;
                if (measured(row, name)) point[keys.get(column) ?? name] = row[column] as number;
                else bounded += 1;
            }
            return point;
        })
        .sort((a, b) => Date.parse(String(a[x])) - Date.parse(String(b[x])));
    return { x, series: [...keys.values()], points, bounded };
}

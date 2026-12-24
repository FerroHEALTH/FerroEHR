// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { BOUND, FUNCTION, UNIT } from '@/lib/build';

/** A column of a built query as its table shows it, with where its row holds what the value means. */
export type ValueColumn = { name: string; at: number; bound?: number; unit?: number; summary?: number };

/** The columns `names` of a built query: a value's bound, unit and function stand with it and in no column of their own. */
export function valueColumns(names: readonly string[]): ValueColumn[] {
    const at = new Map(names.map((name, index) => [name, index]));
    const beside = [BOUND, UNIT, FUNCTION].flatMap((suffix) =>
        names.filter((name) => name.endsWith(suffix) && at.has(name.slice(0, -suffix.length))),
    );
    return names.flatMap((name, index) =>
        beside.includes(name)
            ? []
            : [
                  {
                      name,
                      at: index,
                      bound: at.get(name + BOUND),
                      unit: at.get(name + UNIT),
                      summary: at.get(name + FUNCTION),
                  },
              ],
    );
}

/** The signs of `DV_QUANTIFIED.magnitude_status` that say more than an equals sign. */
const SIGNS: Partial<Record<string, string>> = { '<': '<', '>': '>', '<=': '≤', '>=': '≥', '~': '~' };

/** What stands before and after the value `column` shows in `row`: its bound, and its unit and function. */
export function around(column: ValueColumn, row: readonly unknown[]): { before: string; after: string } {
    const text = (at: number | undefined) => {
        const value = at === undefined ? null : row[at];
        return typeof value === 'string' ? value : '';
    };
    const summary = text(column.summary);
    return {
        before: SIGNS[text(column.bound)] ?? '',
        after: [text(column.unit), summary === '' ? '' : `(${summary})`].filter(Boolean).join(' '),
    };
}

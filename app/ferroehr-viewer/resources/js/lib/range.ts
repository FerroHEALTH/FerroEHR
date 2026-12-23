// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** A range by its bounds, each end closed unless it is said to be open. */
export type Range = { min: string | null; max: string | null; minOpen?: boolean; maxOpen?: boolean };

/**
 * The text of a range: `0 to 1000` when both ends are in it, one value when they are the same, and
 * else each bound with its sign, as `≥ 0, < 1000`.
 */
export function rangeText({ min, max, minOpen = false, maxOpen = false }: Range, to: string): string {
    if (min !== null && max !== null && !minOpen && !maxOpen) return min === max ? min : `${min} ${to} ${max}`;
    return [
        min === null ? null : `${minOpen ? '>' : '≥'} ${min}`,
        max === null ? null : `${maxOpen ? '<' : '≤'} ${max}`,
    ]
        .filter((bound) => bound !== null)
        .join(', ');
}

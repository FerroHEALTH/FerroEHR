// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { toast } from '@ferrohealth/ui';

/** The address of a stored query's page `view` (its definition when absent) or of its export, by its qualified name. */
export function storedHref(qualified: string, view?: 'run' | 'versions' | 'export'): string {
    const base = `/queries/stored/${qualified}`;
    return view ? `${base}/${view}` : base;
}

/** Puts a stored query's qualified name on the clipboard and says so with `copied`. */
export function copyQualified(qualified: string, copied: string): void {
    void navigator.clipboard.writeText(qualified).then(() => toast(copied));
}

/** A query's `$` parameters as AQL writes them, joined with commas. */
export function written(parameters: readonly string[]): string {
    return parameters.map((name) => `$${name}`).join(', ');
}

/** One line of a comparison: kept in both texts, removed from the older or added in the newer. */
export type DiffLine = { kind: 'same' | 'removed' | 'added'; text: string };

/** The lines of `before` and `after` as a line diff over their longest common subsequence, in order. */
export function lineDiff(before: string, after: string): DiffLine[] {
    const a = before.split('\n');
    const b = after.split('\n');
    const longest: number[][] = Array.from({ length: a.length + 1 }, () =>
        Array.from({ length: b.length + 1 }, () => 0),
    );
    for (let i = a.length - 1; i >= 0; i -= 1) {
        for (let j = b.length - 1; j >= 0; j -= 1) {
            const row = longest[i] ?? [];
            row[j] =
                a[i] === b[j]
                    ? (longest[i + 1]?.[j + 1] ?? 0) + 1
                    : Math.max(longest[i + 1]?.[j] ?? 0, row[j + 1] ?? 0);
        }
    }
    const lines: DiffLine[] = [];
    let i = 0;
    let j = 0;
    while (i < a.length || j < b.length) {
        if (i < a.length && j < b.length && a[i] === b[j]) {
            lines.push({ kind: 'same', text: a[i] ?? '' });
            i += 1;
            j += 1;
        } else if (i < a.length && (j >= b.length || (longest[i + 1]?.[j] ?? 0) >= (longest[i]?.[j + 1] ?? 0))) {
            lines.push({ kind: 'removed', text: a[i] ?? '' });
            i += 1;
        } else {
            lines.push({ kind: 'added', text: b[j] ?? '' });
            j += 1;
        }
    }
    return lines;
}

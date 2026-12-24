// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useState } from 'react';

/** What a run on screen was asked with, and whether the form asks for something else by now. */
export type Asked<T> = { of: T | null; changed: boolean; keep: (asked: T) => void };

/** Whether two forms ask for the same, whatever the order of their members. */
export function sameAsk(one: unknown, other: unknown): boolean {
    const sorted = (value: unknown) =>
        JSON.stringify(value, (_, member: unknown) =>
            typeof member === 'object' && member !== null && !Array.isArray(member)
                ? Object.fromEntries(Object.entries(member).sort(([a], [b]) => (a < b ? -1 : 1)))
                : member,
        );
    return sorted(one) === sorted(other);
}

/**
 * Keeps what the run on screen was asked with beside the form's own `now`, so that its pages stay
 * pages of one query. It holds no run after the page is opened anew, since the values a query
 * compares stay out of what the page is opened with.
 */
export function useRan<T>(now: T): Asked<T> {
    const [of, keep] = useState<T | null>(null);
    return { of, changed: of !== null && !sameAsk(of, now), keep };
}

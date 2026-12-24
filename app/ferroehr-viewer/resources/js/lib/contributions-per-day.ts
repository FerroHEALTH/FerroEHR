// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** What the chart reads of the window (`views::contributions::Window`): its rows newest first. */
type Window = { from: string; rows: readonly { committed: string }[]; capped: boolean };

/** The calendar day of an instant, `YYYY-MM-DD` in UTC. */
function utcDayOf(iso: string): string {
    return new Date(iso).toISOString().slice(0, 10);
}

/** The first day the chart may count: the window's, or the oldest listed one's where the page does not list them all. */
export function firstDay(window: Window): string {
    const oldest = window.rows.at(-1);
    return utcDayOf(window.capped && oldest ? oldest.committed : window.from);
}

/** The contributions of each day from the first one the page lists all of to today, oldest first. */
export function perDay(window: Window, now: string): { day: string; count: number }[] {
    const counts = new Map<string, number>();
    for (const row of window.rows) counts.set(utcDayOf(row.committed), (counts.get(utcDayOf(row.committed)) ?? 0) + 1);
    const days: { day: string; count: number }[] = [];
    const last = utcDayOf(now);
    for (let at = new Date(`${firstDay(window)}T00:00:00Z`); ; at.setUTCDate(at.getUTCDate() + 1)) {
        const day = at.toISOString().slice(0, 10);
        days.push({ day, count: counts.get(day) ?? 0 });
        if (day >= last) break;
    }
    return days;
}

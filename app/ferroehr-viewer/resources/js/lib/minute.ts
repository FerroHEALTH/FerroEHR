// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The instant `iso` as a `datetime-local` value in this browser's time zone, to the minute. */
export function localMinute(iso: string): string {
    const at = new Date(iso);
    const pad = (value: number) => String(value).padStart(2, '0');
    return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

/** The `datetime-local` value `local` as an RFC 3339 instant, or empty when it names none. */
export function instant(local: string): string {
    const at = new Date(local);
    return local === '' || Number.isNaN(at.getTime()) ? '' : at.toISOString();
}

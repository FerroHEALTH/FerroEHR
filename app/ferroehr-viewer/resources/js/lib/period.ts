// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/**
 * The bound a save leaves a relationship with, empty for none: what the field holds, or the stored
 * bound the field could not show. A bound that is only a month or a year is no calendar day, so its
 * field is empty while the CDR keeps it.
 */
export function savedBound(field: string, stored: string | null, day: string | null): string {
    return field === '' && day === null ? (stored ?? '') : field;
}

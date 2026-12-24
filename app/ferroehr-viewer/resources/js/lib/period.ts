// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { dateWriter, useLocale, utcDay, type DateFormat } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';

/**
 * `value` as a calendar day in `locale` and `dateFormat`. A day has no time zone, so none moves it
 * to the day before, and a month or a year alone stays as it is stored.
 */
export function calendarDay(value: string, locale: string, dateFormat: DateFormat): string {
    return /^\d{4}-\d{2}-\d{2}$/.test(value) ? dateWriter(locale, 'UTC', dateFormat).date(utcDay(value)) : value;
}

/** The writer of the days of a relationship, in the page's language and the person's date format. */
export function useCalendarDay(): (value: string) => string {
    const locale = useLocale();
    const { preferences } = usePage().props;
    return (value) => calendarDay(value, locale, preferences.dateFormat);
}

/**
 * The bound a save leaves a relationship with, empty for none: what the field holds, or the stored
 * bound the field could not show. A bound that is only a month or a year is no calendar day, so its
 * field is empty while the CDR keeps it.
 */
export function savedBound(field: string, stored: string | null, day: string | null): string {
    return field === '' && day === null ? (stored ?? '') : field;
}

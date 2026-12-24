// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The one reader of the dates and times a record holds (BASE 1.3.0 `foundation_types`, Time Types):
// ISO 8601 in its extended and its compact form, whole or partial, with an offset or without one. It
// keeps the parts that were recorded and never adds one.
//
// The rule of the viewer: a time out of a record goes through this file, whether a composition, a
// party, a relationship, a grant or a restriction holds it. `useFormat()` writes what the CDR states
// itself: a commit, an audit, a version, a log entry, a mark it placed. The first keeps the clock of
// the place, the second is in the reader's zone, so one column never has both.

import { dateWriter, type DateFormat } from '@ferrohealth/ui';

import { fill } from '@/lib/format';

/** A recorded date or date-time: each part as it was stated, the later ones absent when they were not. */
export type Recorded = Readonly<{
    year: number;
    month?: number;
    day?: number;
    hour?: number;
    minute?: number;
    /** The second with its fraction, in milliseconds. */
    milliseconds?: number;
    /** The offset from UTC in minutes, absent when none was recorded. */
    offset?: number;
    /** Whether the offset is `Z`: an instant is stated, and the local time at the place is not. */
    instant?: true;
}>;

// A date, a time of day and an offset, each in the extended or the compact form: the CDR takes a value
// that mixes them, and stored data holds such.
const DATE = /^(\d{4})(?:-(\d{2})(?:-(\d{2}))?|(\d{2})(\d{2})?)?$/;
const TIME = /^(\d{2})(?::(\d{2})(?::(\d{2})(?:[.,](\d+))?)?|(\d{2})(?:(\d{2})(?:[.,](\d+))?)?)?$/;
const OFFSET = /(?:Z|[+-](?:[01]\d|2[0-3])(?::?[0-5]\d)?)$/;

/** The minutes of `Z`, `+01`, `+0100` or `+01:00`. */
function minutesOf(offset: string): number {
    if (offset === 'Z') return 0;
    const digits = offset.slice(1).replace(':', '');
    const minutes = Number(digits.slice(0, 2)) * 60 + Number(digits.slice(2) || 0);
    return offset.startsWith('-') ? -minutes : minutes;
}

/** Midnight UTC of a day; `Date.UTC` alone would take the year 26 for 1926. */
function utc(year: number, month: number, day: number): number {
    return new Date(0).setUTCFullYear(year, month - 1, day);
}

/**
 * The parts of `text`, or null for a text that is no date or date-time of openEHR: another notation, a
 * day the calendar does not hold, `24:00`, a fraction of a minute or of an hour.
 */
export function readRecorded(text: string): Recorded | null {
    const [dated = '', timed, ...rest] = text.split('T');
    const zone = timed === undefined ? undefined : OFFSET.exec(timed)?.[0];
    const date = DATE.exec(dated);
    const time = timed === undefined ? null : TIME.exec(timed.slice(0, timed.length - (zone?.length ?? 0)));
    if (!date || rest.length > 0 || (timed !== undefined && !time)) return null;
    const part = (digits: string | undefined) => (digits === undefined ? undefined : Number(digits));
    const [year = 0, month, day] = [part(date[1]), part(date[2] ?? date[4]), part(date[3] ?? date[5])];
    const [hour, minute, second] = [part(time?.[1]), part(time?.[2] ?? time?.[5]), part(time?.[3] ?? time?.[6])];
    const fraction = time?.[4] ?? time?.[7] ?? '0';
    if (hour !== undefined && day === undefined) return null;
    if (month !== undefined && (month < 1 || month > 12)) return null;
    if (day !== undefined && (day < 1 || new Date(utc(year, month ?? 1, day)).getUTCDate() !== day)) return null;
    if ((hour ?? 0) > 23 || (minute ?? 0) > 59 || (second ?? 0) > 59) return null;
    const offset = zone === undefined ? undefined : minutesOf(zone);
    return {
        year,
        ...(month !== undefined && { month }),
        ...(day !== undefined && { day }),
        ...(hour !== undefined && { hour }),
        ...(minute !== undefined && { minute }),
        ...(second !== undefined && { milliseconds: second * 1000 + Math.trunc(Number(`0.${fraction}`) * 1000) }),
        ...(offset !== undefined && { offset }),
        ...(zone === 'Z' && { instant: true as const }),
    };
}

/** A time of day by its parts, with its offset as it is written; null for a text that is none (`Iso8601_time`). */
function readClock(text: string): Readonly<{ parts: [string, string?, string?]; zone?: string }> | null {
    const zone = OFFSET.exec(text)?.[0];
    const time = TIME.exec(text.slice(0, text.length - (zone?.length ?? 0)));
    if (time?.[1] === undefined) return null;
    const [hour, minute, second] = [time[1], time[2] ?? time[5], time[3] ?? time[6]];
    if (Number(hour) > 23 || Number(minute ?? 0) > 59 || Number(second ?? 0) > 59) return null;
    return { parts: [hour, minute, second], ...(zone !== undefined && { zone }) };
}

/** The clock of the record as an instant of UTC, each absent part at its lowest. */
function clock(at: Recorded): number {
    return (
        utc(at.year, at.month ?? 1, at.day ?? 1) +
        ((at.hour ?? 0) * 60 + (at.minute ?? 0)) * 60_000 +
        (at.milliseconds ?? 0)
    );
}

/**
 * The instant `at` is ordered by, in milliseconds: each absent part at its lowest, and no offset read
 * as UTC.
 *
 * No specification orders a partial date against a whole one, so this is our own design, the order
 * the CDR answers AQL's `ORDER BY` in (`ext.openehr_timestamp`).
 */
export function orderOf(at: Recorded): number {
    return clock(at) - (at.offset ?? 0) * 60_000;
}

/** The instant `at` has passed by: the end of the last part it states, so "2026-05" ends with May. */
export function endOf(at: Recorded): number {
    const from = orderOf(at);
    if (at.milliseconds !== undefined) return from;
    if (at.minute !== undefined) return from + 60_000;
    if (at.hour !== undefined) return from + 3_600_000;
    if (at.day !== undefined) return from + 86_400_000;
    const [year, month] = at.month === undefined || at.month === 12 ? [at.year + 1, 1] : [at.year, at.month + 1];
    return utc(year, month, 1) - (at.offset ?? 0) * 60_000;
}

/**
 * The instant `text` can be drawn at on a time axis, or null: a partial time is a span and not a
 * moment, so a month, a day or an hour has no place. A time to the minute has one.
 */
export function placeOf(text: string): number | null {
    const at = readRecorded(text);
    return at === null || at.minute === undefined ? null : orderOf(at);
}

/** Whether `text` is a whole calendar day and nothing more. */
export function isDay(text: string): boolean {
    const at = readRecorded(text);
    return at?.day !== undefined && at.hour === undefined;
}

/** The later of two recorded times first, one that cannot be read last. */
export function latestFirst(a: string, b: string): number {
    const [left, right] = [readRecorded(a), readRecorded(b)];
    return (right ? orderOf(right) : -Infinity) - (left ? orderOf(left) : -Infinity) || 0;
}

/** The words of a recorded time that no language writer has. */
export type RecordedWords = Readonly<{ hour: string; hourAlone: string; unreadable: string }>;

/** The offset of the zone `timeZone` at `instant`, in minutes. */
function offsetOf(timeZone: string, instant: number): number {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone, timeZoneName: 'longOffset' }).formatToParts(instant);
    const name = parts.find((part) => part.type === 'timeZoneName')?.value.replace('GMT', '') ?? '';
    return name === '' ? 0 : minutesOf(name.slice(0, 6));
}

/** `offset` as "UTC" or "UTC+05:30". */
function zoneText(offset: number): string {
    if (offset === 0) return 'UTC';
    const pad = (value: number) => String(value).padStart(2, '0');
    const minutes = Math.abs(offset);
    return `UTC${offset < 0 ? '-' : '+'}${pad(Math.floor(minutes / 60))}:${pad(minutes % 60)}`;
}

/** Writes a recorded date or time; every writer keeps an unreadable text and says that it is one. */
export type WriteRecorded = Readonly<{
    /** With every part that was recorded, to the minute. */
    written: (text: string) => string;
    /** As `written`, with the UTC text behind it where that is what is stored. */
    long: (text: string) => string;
    /** As `written`, with its seconds where they were recorded and are not zero. */
    full: (text: string) => string;
    /** A time of day alone. Its offset always stands behind it: without a day, no zone has one. */
    clock: (text: string) => string;
    /** No finer than its day. */
    day: (text: string) => string;
    /** Its month and year, for a heading. */
    month: (text: string) => string;
    /** Its day without the year, for an axis. */
    dayMonth: (text: string) => string;
}>;

/**
 * The writers of recorded dates and times in the language `locale` and the date format `dateFormat`.
 *
 * A time with a stated offset keeps the record's own clock: "10:42" stays 10:42 for a reader in another
 * time zone, with the offset behind it where the zone `timeZone` of the page has another one at that
 * moment. A time with `Z` names an instant and no local time, so it is written in `timeZone`.
 *
 * No specification governs this: our own design, on RFC 9557 section 2.2, "If the time in UTC is
 * known, but the offset to local time is unknown, this can be represented with an offset of `Z`",
 * which "differs semantically from an offset of +00:00". BASE reads `Z` as `+0000` and says nothing
 * of how a time is shown.
 */
export function recordedWriter(
    locale: string,
    timeZone: string,
    dateFormat: DateFormat,
    words: RecordedWords,
): WriteRecorded {
    const writer = dateWriter(locale, 'UTC', dateFormat);
    const month = (at: Recorded, form: 'long' | 'short') => {
        const pad = String(at.month).padStart(2, '0');
        if (dateFormat === 'iso') return `${String(at.year).padStart(4, '0')}-${pad}`;
        const named = dateFormat === 'short' && form === 'short' ? '2-digit' : form;
        return new Intl.DateTimeFormat(locale, { month: named, year: 'numeric', timeZone: 'UTC' }).format(clock(at));
    };
    const date = (at: Recorded, form: 'long' | 'short' = 'short') => {
        if (at.month === undefined) return String(at.year).padStart(4, '0');
        return at.day === undefined ? month(at, form) : writer.date(new Date(clock(at)));
    };
    // An hour alone in UTC stays there: in a zone of a half hour it would be parts of two.
    const here = (at: Recorded): Recorded => {
        if (!at.instant || at.minute === undefined) return at;
        const offset = offsetOf(timeZone, orderOf(at));
        const local = new Date(clock(at) + offset * 60_000);
        return {
            year: local.getUTCFullYear(),
            month: local.getUTCMonth() + 1,
            day: local.getUTCDate(),
            hour: local.getUTCHours(),
            minute: local.getUTCMinutes(),
            ...(at.milliseconds !== undefined && { milliseconds: at.milliseconds }),
            offset,
        };
    };
    const zone = (at: Recorded) =>
        at.offset === undefined || at.offset === offsetOf(timeZone, orderOf(at)) ? '' : ` ${zoneText(at.offset)}`;
    const read = (write: (at: Recorded) => string) => (text: string) => {
        const at = readRecorded(text);
        return at === null ? fill(words.unreadable, { text }) : write(here(at));
    };
    const write = (seconds: boolean) =>
        read((at) => {
            if (at.hour === undefined) return date(at);
            const now = new Date(clock(at));
            if (at.minute === undefined)
                return fill(words.hour, { date: date(at), hour: String(at.hour).padStart(2, '0') }) + zone(at);
            const fine = seconds && Math.floor((at.milliseconds ?? 0) / 1000) > 0;
            return (
                (fine ? `${date(at)}${dateFormat === 'iso' ? ' ' : ', '}${writer.time(now)}` : writer.moment(now)) +
                zone(at)
            );
        });
    const written = write(false);
    return {
        written,
        full: write(true),
        clock: (text) => {
            const at = readClock(text);
            if (at === null) return fill(words.unreadable, { text });
            const [hour, minute, second] = at.parts;
            const told = [hour, minute, Number(second ?? 0) > 0 ? second : undefined].filter(
                (part) => part !== undefined,
            );
            const clocked = minute === undefined ? fill(words.hourAlone, { hour }) : told.join(':');
            return clocked + (at.zone === undefined ? '' : ` ${zoneText(minutesOf(at.zone))}`);
        },
        long: (text) => (readRecorded(text)?.instant ? `${written(text)} (${text})` : written(text)),
        day: read((at) => date(at)),
        month: read((at) => (at.month === undefined ? date(at) : month(at, 'long'))),
        dayMonth: read((at) => (at.day === undefined ? date(at) : writer.dayMonth(new Date(clock(at))))),
    };
}

/** The whole years from the day `birth` to `now`, or null where the birth is not recorded to the day. */
export function ageAt(birth: string, now: string): number | null {
    const born = readRecorded(birth);
    if (born?.month === undefined || born.day === undefined) return null;
    const today = new Date(now);
    const [month, day] = [today.getUTCMonth() + 1, today.getUTCDate()];
    const before = month < born.month || (month === born.month && day < born.day);
    return today.getUTCFullYear() - born.year - (before ? 1 : 0);
}

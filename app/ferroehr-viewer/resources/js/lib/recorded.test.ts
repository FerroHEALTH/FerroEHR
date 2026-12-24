// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { ageAt, isDay, latestFirst, orderOf, placeOf, readRecorded, recordedWriter } from './recorded';

const words = { hour: '{date}, {hour} h', hourAlone: '{hour} h', unreadable: '{text} (not a readable date)' };
const amsterdam = recordedWriter('en', 'Europe/Amsterdam', 'medium', words);

// BASE 1.3.0 `foundation_types`: Iso8601_date, Iso8601_date_time and their partial variants.
describe('a recorded date and time', () => {
    it('is read with the parts it has, in the extended and the compact form', () => {
        expect(readRecorded('2026')).toEqual({ year: 2026 });
        expect(readRecorded('2026-05')).toEqual({ year: 2026, month: 5 });
        expect(readRecorded('202605')).toEqual({ year: 2026, month: 5 });
        expect(readRecorded('2026-12-18T10')).toEqual({ year: 2026, month: 12, day: 18, hour: 10 });
        expect(readRecorded('20261218T1042+0100')).toEqual({
            year: 2026,
            month: 12,
            day: 18,
            hour: 10,
            minute: 42,
            offset: 60,
        });
        expect(readRecorded('2026-12-18T10:42:07,5-05:30')).toEqual({
            year: 2026,
            month: 12,
            day: 18,
            hour: 10,
            minute: 42,
            milliseconds: 7500,
            offset: -330,
        });
    });

    // openEHR's own conformance data and the CDR mix the two forms in one value.
    it('is read with the date, the time and the offset each in its own form', () => {
        const at = { year: 2026, month: 12, day: 18, hour: 10, minute: 42, milliseconds: 0 };
        expect(readRecorded('2026-12-18T10:42:00+0100')).toEqual({ ...at, offset: 60 });
        expect(readRecorded('2026-12-18T104200Z')).toEqual({ ...at, offset: 0, instant: true });
        expect(readRecorded('20261218T10:42:00-05:30')).toEqual({ ...at, offset: -330 });
        expect(readRecorded('2026-1218')).toBeNull();
        expect(readRecorded('2026-12-18T1042:00')).toBeNull();
        expect(readRecorded('2026-12-18T10T42')).toBeNull();
        expect(readRecorded('2026-12-18T')).toBeNull();
        expect(readRecorded('2026-12-18Z')).toBeNull();
    });

    it('is not read where openEHR leaves the form out', () => {
        for (const text of [
            '',
            'May 2026',
            '2026-13',
            '2026-02-30',
            '2026-5',
            '2026-W51-5',
            '2026-352',
            '2026-12-18T24:00:00',
            '2026-12-18T10,5',
            '2026-12-18T10:42,5',
            '2026-12-18T10:60',
            '2026-12-18 10:42',
            '+02026-12-18',
            '2026-12T10:42',
            '2026-12-18T10:42+24:00',
            '2026-12-18T10:42+01:75',
        ])
            expect(readRecorded(text), text).toBeNull();
        expect(readRecorded('2024-02-29')).not.toBeNull();
    });

    it('is written with the parts it has, and none is made up', () => {
        expect(amsterdam.written('2026')).toBe('2026');
        expect(amsterdam.written('2026-05')).toBe('May 2026');
        expect(amsterdam.written('2026-12-18')).toBe('18 Dec 2026');
        expect(amsterdam.written('2026-12-18T10+01')).toBe('18 Dec 2026, 10 h');
        expect(amsterdam.written('2026-12-18T10:42:00,5+01')).toBe('18 Dec 2026, 10:42');
        const dutch = recordedWriter('nl', 'Europe/Amsterdam', 'medium', { ...words, hour: '{date}, {hour} uur' });
        expect(dutch.written('2026-05')).toBe('mei 2026');
        expect(dutch.written('2026-12-18T10')).toBe('18 dec 2026, 10 uur');
        const iso = recordedWriter('en', 'Europe/Amsterdam', 'iso', words);
        expect(iso.written('202605')).toBe('2026-05');
        expect(iso.written('20261218T1042')).toBe('2026-12-18 10:42');
    });

    it('writes a day as that day west of Greenwich too, and adds no day to a month or a year', () => {
        const newYork = recordedWriter('en', 'America/New_York', 'medium', words);
        expect(newYork.day('2027-03-31')).toBe('31 Mar 2027');
        expect(newYork.day('2027-03')).toBe('Mar 2027');
        expect(newYork.day('2027')).toBe('2027');
        expect(newYork.day('2027-03-31T02:00:00Z')).toBe('30 Mar 2027');
    });

    it('keeps the clock of the record, with its offset where the page has another', () => {
        expect(amsterdam.written('2026-12-18T10:42:00+01:00')).toBe('18 Dec 2026, 10:42');
        expect(amsterdam.written('2026-12-18T10:42:00+00:00')).toBe('18 Dec 2026, 10:42 UTC');
        const london = recordedWriter('en', 'Europe/London', 'medium', words);
        expect(london.written('2026-12-18T10:42:00+00:00')).toBe('18 Dec 2026, 10:42');
        expect(amsterdam.written('2026-07-18T10:42:00+01:00')).toBe('18 Jul 2026, 10:42 UTC+01:00');
        expect(amsterdam.written('2026-12-18T23:30:00-05:30')).toBe('18 Dec 2026, 23:30 UTC-05:30');
        expect(amsterdam.written('2026-12-18T10:42:00')).toBe('18 Dec 2026, 10:42');
        expect(amsterdam.day('2026-12-18T23:30:00-05:00')).toBe('18 Dec 2026');
    });

    // RFC 9557 section 2.2: `Z` says that the offset to local time is unknown.
    it('writes an instant in the zone of the page, and gives the stored text in its long form', () => {
        expect(amsterdam.written('2026-12-18T09:50:00Z')).toBe('18 Dec 2026, 10:50');
        expect(amsterdam.written('2026-07-18T09:50:00Z')).toBe('18 Jul 2026, 11:50');
        expect(amsterdam.written('2026-12-31T23:30:00Z')).toBe('1 Jan 2027, 00:30');
        expect(amsterdam.day('2026-12-31T23:30:00Z')).toBe('1 Jan 2027');
        expect(amsterdam.month('2026-12-31T23:30:00Z')).toBe('January 2027');
        expect(amsterdam.long('2026-12-18T09:50:00Z')).toBe('18 Dec 2026, 10:50 (2026-12-18T09:50:00Z)');
        expect(amsterdam.long('2026-12-18T10:50:00+01:00')).toBe('18 Dec 2026, 10:50');
        expect(amsterdam.written('2026-12-18T09Z')).toBe('18 Dec 2026, 09 h UTC');
    });

    it('stands as it is where it cannot be read, and says so', () => {
        const text = 'last summer';
        for (const write of Object.values(amsterdam)) expect(write(text)).toBe('last summer (not a readable date)');
    });

    it('writes a time of day with its offset, and seconds where a value is read whole', () => {
        expect(amsterdam.clock('14:30')).toBe('14:30');
        expect(amsterdam.clock('1430')).toBe('14:30');
        expect(amsterdam.clock('14')).toBe('14 h');
        expect(amsterdam.clock('14:30:07,5+0100')).toBe('14:30:07 UTC+01:00');
        expect(amsterdam.clock('14:30:00Z')).toBe('14:30 UTC');
        for (const text of ['24:00', '14:60', '2 pm'])
            expect(amsterdam.clock(text)).toBe(`${text} (not a readable date)`);
        expect(amsterdam.full('2026-12-18T10:42:07Z')).toBe('18 Dec 2026, 11:42:07');
        expect(amsterdam.full('2026-12-18T10:42:00+01:00')).toBe('18 Dec 2026, 10:42');
        expect(amsterdam.full('2026-05')).toBe('May 2026');
    });

    it('heads a month and marks an axis', () => {
        expect(amsterdam.month('2026-12-18T10:42:00Z')).toBe('December 2026');
        expect(amsterdam.month('2026')).toBe('2026');
        expect(amsterdam.dayMonth('2026-12-18T10:42:00Z')).toBe('18 Dec');
    });
});

describe('the order and the place of a recorded time', () => {
    it('orders a partial one by its lowest moment, as the CDR does, and an unreadable one last', () => {
        const times = ['x', '2026-05', '2026-05-01T00:00:01Z', '2026-05-01T01:00:00+02:00', '2026', '2026-05-01T10'];
        expect(times.sort(latestFirst)).toEqual([
            '2026-05-01T10',
            '2026-05-01T00:00:01Z',
            '2026-05',
            '2026-05-01T01:00:00+02:00',
            '2026',
            'x',
        ]);
        expect(orderOf({ year: 26 })).toBeLessThan(orderOf({ year: 1926 }));
    });

    it('has no place on a time axis when it is a span', () => {
        for (const text of ['2026', '2026-05', '2026-12-18', '2026-12-18T10', 'x']) expect(placeOf(text)).toBeNull();
        expect(placeOf('2026-12-18T10:42')).toBe(Date.UTC(2026, 11, 18, 10, 42));
        expect(placeOf('2026-12-18T10:42:00,5+01')).toBe(Date.UTC(2026, 11, 18, 9, 42, 0, 500));
        expect(isDay('2026-12-18')).toBe(true);
        expect(isDay('2026-12')).toBe(false);
    });
});

describe('ageAt', () => {
    it('gives whole years for a day of birth, and nothing for less', () => {
        expect(ageAt('1980-12-24', '2026-12-23T12:00:00Z')).toBe(45);
        expect(ageAt('1980-12-23', '2026-12-23T12:00:00Z')).toBe(46);
        expect(ageAt('1980-12', '2026-12-23T12:00:00Z')).toBeNull();
        expect(ageAt('1980', '2026-12-23T12:00:00Z')).toBeNull();
    });
});

// The rule at the head of `recorded.ts`. A renamed writer escapes it, so it is a net and no proof.
describe('who writes a time out of a record', () => {
    const sources = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
    const FIELDS = 'start|stop|expiry|onset|resolved|birthDate|time|from|until|lower|upper';
    const broken = new RegExp(
        `(?<![.\\w])(?:date|moment|recent|time|shortTime|dayMonth)\\((?:[\\w.?!]+\\.)?(?:${FIELDS})[,)]`,
    );

    it('is no page that hands a field of the record to the writers of useFormat', () => {
        for (const call of ['date(order.stop)', 'recent(row.time, now)', 'moment(facts.start)', 'date(lower)'])
            expect(call).toMatch(broken);
        for (const call of ['written(row.start)', 'moment(row.recorded)', 'day(order.stop)', 'time(checked)'])
            expect(call).not.toMatch(broken);
        const found = Object.entries(sources)
            .filter(([file]) => !file.includes('.test.'))
            .flatMap(([file, source]) => source.split('\n').map((line, at) => ({ file, line, at: at + 1 })))
            .filter(({ line }) => broken.test(line))
            .map(({ file, line, at }) => `${file}:${String(at)} ${line.trim()}`);
        expect(found).toEqual([]);
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { counted, fill, initials, period } from './format';

describe('fill', () => {
    it('replaces each named value and leaves an unknown name as written', () => {
        expect(fill('{reachable} of {total} {other}', { reachable: 9, total: 11 })).toBe('9 of 11 {other}');
    });
});

describe('counted', () => {
    const forms = { one: '{count} EHR', other: '{count} EHRs' };

    it('writes one EHR in the singular', () => {
        expect(counted('en', 1, forms, '1')).toBe('1 EHR');
    });

    it('writes several EHRs in the plural', () => {
        expect(counted('en', 1204, forms, '1,204')).toBe('1,204 EHRs');
    });

    it('writes no EHRs in the plural', () => {
        expect(counted('nl', 0, forms, '0')).toBe('0 EHRs');
    });
});

describe('initials', () => {
    it('takes the first letters of the first and last words', () => {
        expect(initials('Jordan Sample')).toBe('JS');
        expect(initials('  ada  van Voorbeeld ')).toBe('AV');
        expect(initials('Robin')).toBe('R');
    });

    it('draws nothing without a name', () => {
        expect(initials(null)).toBeUndefined();
        expect(initials('   ')).toBeUndefined();
    });
});

describe('period', () => {
    it('writes a duration of days in words', () => {
        expect(period('en', 'P14D')).toBe('14 days');
    });

    it('writes each unit of a duration and joins them', () => {
        expect(period('en', 'P1Y6M')).toBe('1 year and 6 months');
    });

    it('writes the minutes of a time part', () => {
        expect(period('en', 'PT15M')).toBe('15 minutes');
    });

    it('writes the words of the locale', () => {
        expect(period('nl', 'P5Y')).toBe('5 jaar');
    });

    it('leaves a value that is no ISO 8601 duration as given', () => {
        expect(period('en', 'five years')).toBe('five years');
    });
});

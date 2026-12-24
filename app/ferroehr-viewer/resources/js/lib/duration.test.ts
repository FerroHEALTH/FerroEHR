// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { durationWriter } from './duration';

describe('durationWriter', () => {
    it('writes each part of a duration in words', () => {
        expect(durationWriter('en')('PT24H')).toBe('24 hours');
        expect(durationWriter('en')('P1DT30M')).toBe('1 day 30 minutes');
        expect(durationWriter('nl')('P2W')).toBe('2 weken');
    });

    it('keeps what it cannot read, and a duration of nothing, as recorded', () => {
        expect(durationWriter('en')('PT0S')).toBe('PT0S');
        expect(durationWriter('en')('-P1D')).toBe('-P1D');
        expect(durationWriter('en')('a day')).toBe('a day');
    });
});

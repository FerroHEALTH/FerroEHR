// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { inPeriod, periodsOf } from './chart-period';

const at = (...days: string[]) => days.map((day) => Date.parse(`${day}T08:00:00Z`));

describe('periodsOf', () => {
    it('opens on the shortest period that holds the five latest points', () => {
        const moments = at('2026-11-27', '2026-12-16', '2026-12-17', '2026-12-17', '2026-12-18', '2026-12-18');
        expect(periodsOf(moments)).toEqual({ offered: [7, 'all'], opening: 7 });
        expect(inPeriod(moments, 7)).toBe(5);
    });

    it('opens on all where a shorter period holds fewer than five of more points', () => {
        const moments = at('2026-01-10', '2026-11-27', '2026-12-16', '2026-12-17', '2026-12-18');
        expect(periodsOf(moments)).toEqual({ offered: [7, 30, 'all'], opening: 'all' });
    });

    it('offers no period that shows what a shorter one shows, or a single point', () => {
        expect(periodsOf(at('2026-12-16', '2026-12-18'))).toEqual({ offered: ['all'], opening: 'all' });
        expect(periodsOf(at('2024-12-18', '2026-12-18'))).toEqual({ offered: ['all'], opening: 'all' });
        expect(periodsOf([])).toEqual({ offered: [], opening: 'all' });
    });

    it('counts a point at the very start of the period as in it', () => {
        expect(inPeriod(at('2026-12-11', '2026-12-18'), 7)).toBe(2);
        expect(inPeriod(at('2026-12-10', '2026-12-18'), 7)).toBe(1);
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { offChart } from './off-chart';

const row = { value: '5', over: null, units: 'mg/L', summarised: null, time: '2026-12-18T10:42:00Z' };

describe('offChart', () => {
    it('draws a number of the unit at a complete time', () => {
        expect(offChart(row, 'mg/L')).toBeNull();
        expect(offChart({ ...row, value: '0' }, 'mg/L')).toBeNull();
    });

    it('names the one reason that holds', () => {
        expect(offChart({ ...row, value: null }, 'mg/L')).toBe('number');
        expect(offChart({ ...row, over: '8' }, 'mg/L')).toBe('number');
        expect(offChart({ ...row, summarised: {} }, 'mg/L')).toBe('interval');
        expect(offChart(row, 'mmol/L')).toBe('unit');
        for (const time of ['2026-05', '2026-12-18', '2026-12-18T10', 'before the summer', null])
            expect(offChart({ ...row, time }, 'mg/L')).toBe('time');
    });
});

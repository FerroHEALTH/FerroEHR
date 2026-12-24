// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { chartOf } from './result';

const ran = (columns: string[], rows: unknown[][]) => ({
    columns,
    rows,
    page: 0,
    size: 25,
    more: false,
    request: '',
    windowed: false,
    unordered: false,
});

describe('chartOf', () => {
    it('charts the numeric columns over the column of instants, oldest first', () => {
        const chart = chartOf(
            ran(
                ['time', 'systolic', 'uid'],
                [
                    ['2026-12-18T10:42:00Z', 128, 'a'],
                    ['2026-12-16T19:40:00Z', 131, 'b'],
                ],
            ),
        );
        expect(chart?.x).toBe('time');
        expect(chart?.series).toEqual(['systolic']);
        expect(chart?.points[0]).toEqual({ time: '2026-12-16T19:40:00Z', systolic: 131 });
    });

    it('leaves out a value with a bound, and a column in more than one unit', () => {
        const columns = ['time', 'crp', 'crp_bound', 'weight', 'weight_unit'];
        const chart = chartOf(
            ran(columns, [
                ['2026-12-16T19:40:00Z', 5, '<', 70, 'kg'],
                ['2026-12-18T10:42:00Z', 104, null, 154, '[lb_av]'],
            ]),
        );
        expect(chart?.series).toEqual(['crp']);
        expect(chart?.points).toEqual([{ time: '2026-12-16T19:40:00Z' }, { time: '2026-12-18T10:42:00Z', crp: 104 }]);
        expect(chart?.bounded).toBe(1);
    });

    it('leaves out a mean and a value that is absent, and keeps the readings of the column', () => {
        const chart = chartOf(
            ran(
                ['time', 'pulse', 'pulse_unit', 'pulse_function'],
                [
                    ['2026-12-16T19:40:00Z', 71, '/min', null],
                    ['2026-12-17T19:40:00Z', null, null, null],
                    ['2026-12-18T10:42:00Z', 90, '/min', 'mean'],
                ],
            ),
        );
        expect(chart?.points).toEqual([
            { time: '2026-12-16T19:40:00Z', pulse: 71 },
            { time: '2026-12-17T19:40:00Z' },
            { time: '2026-12-18T10:42:00Z' },
        ]);
        expect(chart?.bounded).toBe(1);
    });

    it('keeps two columns of one name apart', () => {
        const chart = chartOf(
            ran(
                ['time', 'n', 'n'],
                [
                    ['2026-12-18', 1, 10],
                    ['2026-12-19', 2, 20],
                ],
            ),
        );
        expect(chart?.series).toEqual(['n', 'n (2)']);
        expect(chart?.points[0]).toEqual({ time: '2026-12-18', n: 1, 'n (2)': 10 });
    });

    it('draws no chart without a column of instants', () => {
        expect(chartOf(ran(['n'], [[1], [2]]))).toBeNull();
    });

    it('draws no chart of one row', () => {
        expect(chartOf(ran(['time', 'n'], [['2026-12-18', 1]]))).toBeNull();
    });
});

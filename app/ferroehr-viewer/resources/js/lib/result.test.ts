// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { chartOf } from './result';

const ran = (columns: string[], rows: unknown[][]) => ({ columns, rows, page: 0, size: 25, more: false, request: '' });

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

    it('orders the points by the moment and not by its text, two of one day among them', () => {
        const rows = [
            ['2026-12-18T00:30:00+01:00', 3],
            ['2026-12-17T23:45:00Z', 4],
            ['2026-11-27T08:10:00Z', 1],
            ['2026-12-17T06:00:00Z', 2],
        ];
        expect(chartOf(ran(['time', 'n'], rows))?.points.map((point) => point.n)).toEqual([1, 2, 3, 4]);
    });

    it('draws no chart without a column of instants', () => {
        expect(chartOf(ran(['n'], [[1], [2]]))).toBeNull();
    });

    it('draws no chart of one row', () => {
        expect(chartOf(ran(['time', 'n'], [['2026-12-18', 1]]))).toBeNull();
    });
});

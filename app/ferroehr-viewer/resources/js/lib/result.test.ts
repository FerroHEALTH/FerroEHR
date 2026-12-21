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

    it('draws no chart without a column of instants', () => {
        expect(chartOf(ran(['n'], [[1], [2]]))).toBeNull();
    });

    it('draws no chart of one row', () => {
        expect(chartOf(ran(['time', 'n'], [['2026-12-18', 1]]))).toBeNull();
    });
});

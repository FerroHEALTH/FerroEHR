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
        expect(chart?.points[0]).toEqual({ time: '2026-12-16T19:40:00.000Z', systolic: 131 });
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

    it('leaves out a time that is a span, and keeps what was recorded of the others', () => {
        const rows = [
            ['2026-05', 1],
            ['2026-12-18T10', 2],
            ['2026-12-18T10:42:00,5+01', 3],
            ['2026-12-17T10:42', 4],
        ];
        const chart = chartOf(ran(['time', 'n'], rows));
        expect(chart?.points.map((point) => point.n)).toEqual([4, 3]);
        expect(chart?.unplaced).toBe(2);
        expect(chart?.recorded.get('2026-12-18T09:42:00.500Z')).toBe('2026-12-18T10:42:00,5+01');
        expect(chartOf(ran(['time', 'n'], rows.slice(0, 3)))).toBeNull();
    });

    it('draws a column of days at its days, and takes no column of codes for years', () => {
        const days = [
            ['2026-12-18', 2],
            ['20261217', 1],
        ];
        expect(chartOf(ran(['day', 'n'], days))?.points.map((point) => point.n)).toEqual([1, 2]);
        const codes = [
            ['1234', 2],
            ['1235', 1],
        ];
        expect(chartOf(ran(['code', 'n'], codes))).toBeNull();
    });

    it('keeps the bound and the unit of a value beside it, and draws no column in more than one unit', () => {
        const columns = ['time', 'crp', 'crp_bound', 'weight', 'weight_unit'];
        const rows = [
            ['2026-12-16T19:40:00Z', 5, '<', 70, 'kg'],
            ['2026-12-17T10:42:00Z', 98, '=', 71, 'kg'],
            ['2026-12-18T10:42:00Z', 104, null, 154, '[lb_av]'],
        ];
        const chart = chartOf(ran(columns, rows));
        expect(chart?.series).toEqual(['crp']);
        expect(chart?.points.map(({ crp, crp_bound }) => [crp, crp_bound])).toEqual([
            [5, '<'],
            [98, '='],
            [104, undefined],
        ]);
        expect(chart?.summed).toBe(0);
        expect(chartOf(ran(columns, rows.slice(0, 2)))?.series).toEqual(['crp', 'weight']);
    });

    it('joins a reading between a mean and an absent value to the next one, so none is unseen', () => {
        const chart = chartOf(
            ran(
                ['time', 'pulse', 'pulse_unit', 'pulse_function'],
                [
                    ['2026-12-15T10:42:00Z', 90, '/min', 'mean'],
                    ['2026-12-16T19:40:00Z', 71, '/min', null],
                    ['2026-12-17T19:40:00Z', null, null, null],
                    ['2026-12-18T10:42:00Z', 74, '/min', 'actual'],
                ],
            ),
        );
        expect(chart?.points).toEqual([
            { time: '2026-12-16T19:40:00.000Z', pulse: 71, pulse_unit: '/min' },
            { time: '2026-12-18T10:42:00.000Z', pulse: 74, pulse_unit: '/min' },
        ]);
        expect(chart?.summed).toBe(1);
    });

    it('keeps a lone reading of a second series among the points of the first', () => {
        const chart = chartOf(
            ran(
                ['time', 'systolic', 'pulse'],
                [
                    ['2026-12-16T19:40:00Z', 128, null],
                    ['2026-12-17T19:40:00Z', 131, 71],
                    ['2026-12-18T19:40:00Z', 124, null],
                ],
            ),
        );
        expect(chart?.series).toEqual(['systolic', 'pulse']);
        expect(chart?.points.map(({ pulse }) => pulse)).toEqual([undefined, 71, undefined]);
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
        expect(chart?.points[0]).toEqual({ time: '2026-12-18T00:00:00.000Z', n: 1, 'n (2)': 10 });
    });

    it('draws no chart without a column of instants', () => {
        expect(chartOf(ran(['n'], [[1], [2]]))).toBeNull();
    });

    it('draws no chart of one row', () => {
        expect(chartOf(ran(['time', 'n'], [['2026-12-18', 1]]))).toBeNull();
    });
});

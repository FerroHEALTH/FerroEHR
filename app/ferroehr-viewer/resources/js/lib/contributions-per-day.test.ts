// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { firstDay, perDay } from './contributions-per-day';

const NOW = '2026-12-24T09:00:00Z';
const rows = [
    { committed: '2026-12-24T08:00:00Z' },
    { committed: '2026-12-22T23:30:00Z' },
    { committed: '2026-12-22T07:00:00Z' },
];

test('a window the page lists whole is drawn from its first day, the days without one as zero', () => {
    const drawn = perDay({ from: '2026-12-20T09:00:00Z', rows, capped: false }, NOW);
    expect(drawn.map(({ day, count }) => `${day.slice(8)}:${count}`)).toEqual(['20:0', '21:0', '22:2', '23:0', '24:1']);
});

test('a window the page lists in part is drawn from the oldest one listed', () => {
    const window = { from: '2026-11-24T09:00:00Z', rows, capped: true };
    expect(firstDay(window)).toBe('2026-12-22');
    expect(perDay(window, NOW).map(({ count }) => count)).toEqual([2, 0, 1]);
});

test('a window without a contribution is drawn whole', () => {
    expect(firstDay({ from: '2026-12-20T09:00:00Z', rows: [], capped: false })).toBe('2026-12-20');
});

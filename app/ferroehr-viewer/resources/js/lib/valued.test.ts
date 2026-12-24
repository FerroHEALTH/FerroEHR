// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { around, valueColumns } from './valued';

const names = ['time', 'crp', 'crp_bound', 'crp_unit', 'crp_function', 'free_unit', 'uid'];

describe('the columns of a built query', () => {
    it('keep what a value means with the value, and every other column its own', () => {
        expect(valueColumns(names).map(({ name }) => name)).toEqual(['time', 'crp', 'free_unit', 'uid']);
    });

    it('write a value with its bound, its unit and what an interval made of it', () => {
        const [, crp] = valueColumns(names);
        if (!crp) throw new Error('no column');
        const written = (bound: string | null, unit: string | null, summary: string | null) =>
            around(crp, ['2026-12-01', 5, bound, unit, summary, null, 'x']);
        expect(written('<', 'mg/L', null)).toEqual({ before: '<', after: 'mg/L' });
        expect(written('>=', 'mg/L', 'mean')).toEqual({ before: '≥', after: 'mg/L (mean)' });
        expect(written('=', null, null)).toEqual({ before: '', after: '' });
    });
});

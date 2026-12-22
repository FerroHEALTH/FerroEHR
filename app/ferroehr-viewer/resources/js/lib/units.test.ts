// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { withPrintSymbols } from './units';

describe('withPrintSymbols', () => {
    const symbols = { 'mm[Hg]': 'mm\u00a0Hg', Cel: '°C' };

    it('writes a unit the terminology answered by its print symbol', () => {
        expect(withPrintSymbols([{ units: 'mm[Hg]' }, { units: 'Cel' }], symbols)).toEqual([
            { units: 'mm\u00a0Hg' },
            { units: '°C' },
        ]);
    });

    it('keeps the code of a unit the terminology answered no symbol for', () => {
        expect(withPrintSymbols([{ units: '/min' }], symbols)).toEqual([{ units: '/min' }]);
    });

    it('leaves a value without units as it is', () => {
        expect(withPrintSymbols([{ units: null }], symbols)).toEqual([{ units: null }]);
    });
});

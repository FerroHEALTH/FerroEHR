// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { rangeText } from './range';

describe('rangeText', () => {
    it('joins two bounds that are in the range', () => {
        expect(rangeText({ min: '0', max: '1000' }, 'to')).toBe('0 to 1000');
        expect(rangeText({ min: '5', max: '5' }, 'to')).toBe('5');
    });

    it('signs a bound that is left out or stands alone', () => {
        expect(rangeText({ min: '0', max: '1000', maxOpen: true }, 'to')).toBe('≥ 0, < 1000');
        expect(rangeText({ min: '0', max: null }, 'to')).toBe('≥ 0');
        expect(rangeText({ min: null, max: '10' }, 'to')).toBe('≤ 10');
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { magnitudeWriter, plainMagnitude } from './magnitude';

describe('a magnitude', () => {
    it('is written with the decimals it was stated in', () => {
        expect(plainMagnitude(5, 1)).toBe('5.0');
        expect(plainMagnitude(4.1, 2)).toBe('4.10');
        expect(plainMagnitude(104, 0)).toBe('104');
        expect(magnitudeWriter('nl')(5, 1)).toBe('5,0');
    });

    it('gets no decimal nobody stated', () => {
        expect(plainMagnitude(5.0, null)).toBe('5');
        expect(plainMagnitude(5.0, -1)).toBe('5');
        expect(plainMagnitude(7.5, -1)).toBe('7.5');
    });

    it('is never rounded to nothing', () => {
        expect(magnitudeWriter('en')(0.0004, null)).toBe('0.0004');
        expect(magnitudeWriter('en')(1.23456, null)).toBe('1.23456');
        expect(plainMagnitude(0.0000001, null)).toBe('0.0000001');
        expect(plainMagnitude(0.04, 1)).toBe('0.04');
    });

    it('drops the noise of a float under the precision it was stated in', () => {
        expect(plainMagnitude(5.300000000000001, 1)).toBe('5.3');
    });

    it('is grouped in a page and not in a document', () => {
        expect(magnitudeWriter('en')(12500, null)).toBe('12,500');
        expect(plainMagnitude(12500, null)).toBe('12500');
    });
});

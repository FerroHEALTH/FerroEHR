// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { sameAsk } from './use-ran';

describe('whether a form still asks what ran', () => {
    const ran = { aql: 'SELECT 1', parameters: { a: '1', b: '2' } };

    it('does in any order of its parameters', () => {
        expect(sameAsk(ran, { parameters: { b: '2', a: '1' }, aql: 'SELECT 1' })).toBe(true);
    });

    it('does not with another text or another value', () => {
        expect(sameAsk(ran, { ...ran, aql: 'SELECT 2' })).toBe(false);
        expect(sameAsk(ran, { ...ran, parameters: { a: '1', b: '3' } })).toBe(false);
    });
});

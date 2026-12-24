// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { keptState } from './lifecycle';

describe('the state a new version starts with', () => {
    it('is the one the version has', () => {
        expect(keptState({ lifecycle: '553', nextStates: ['553', '532', '801'] })).toBe('553');
        expect(keptState({ lifecycle: '532', nextStates: ['532', '553', '800'] })).toBe('532');
    });

    it('is asked where the version cannot stay in it', () => {
        expect(keptState({ lifecycle: '800', nextStates: ['532', '553'] })).toBe('');
        expect(keptState({ lifecycle: '801', nextStates: ['553'] })).toBe('');
        expect(keptState({ lifecycle: null, nextStates: [] })).toBe('');
    });
});

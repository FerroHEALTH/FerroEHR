// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { fill } from './format';

describe('fill', () => {
    it('replaces each named value and leaves an unknown name as written', () => {
        expect(fill('{reachable} of {total} {other}', { reachable: 9, total: 11 })).toBe('9 of 11 {other}');
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { counted, fill } from './format';

describe('fill', () => {
    it('replaces each named value and leaves an unknown name as written', () => {
        expect(fill('{reachable} of {total} {other}', { reachable: 9, total: 11 })).toBe('9 of 11 {other}');
    });
});

describe('counted', () => {
    const forms = { one: '{count} EHR', other: '{count} EHRs' };

    it('writes one EHR in the singular', () => {
        expect(counted('en', 1, forms, '1')).toBe('1 EHR');
    });

    it('writes several EHRs in the plural', () => {
        expect(counted('en', 1204, forms, '1,204')).toBe('1,204 EHRs');
    });

    it('writes no EHRs in the plural', () => {
        expect(counted('nl', 0, forms, '0')).toBe('0 EHRs');
    });
});

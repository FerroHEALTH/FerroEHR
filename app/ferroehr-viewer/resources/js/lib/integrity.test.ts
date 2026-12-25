// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { after, BEGUN, KEPT, type Mismatch } from './integrity';

const found: Mismatch = {
    object: '8849182c-82ad-4088-a07f-48ead4180515',
    version: 2,
    kind: 'COMPOSITION',
    defect: 'content_differs',
};

describe('after', () => {
    it('is stopped, and no pass, without the counts of the end', () => {
        const at = after(BEGUN, { state: 'running', checked: 500, mismatchCount: 0 });
        for (const step of [null, { state: 'stopped' } as const]) {
            expect(after(at, step)).toMatchObject({ checked: 500, end: 'stopped' });
        }
    });

    it('counts every mismatch and keeps the first ones', () => {
        let sweep = BEGUN;
        for (let n = 0; n <= KEPT; n += 1) sweep = after(sweep, { state: 'mismatch', found });
        expect(sweep.mismatchCount).toBe(KEPT + 1);
        expect(sweep.mismatches).toHaveLength(KEPT);
    });

    it('ends with the counts of the CDR', () => {
        const value = { checked: 128, withBody: 126, mismatchCount: 1, elapsedMs: 431 };
        const sweep = after(after(BEGUN, { state: 'mismatch', found }), { state: 'read', value });
        expect(sweep).toEqual({ checked: 128, mismatchCount: 1, mismatches: [found], end: { report: value } });
    });
});

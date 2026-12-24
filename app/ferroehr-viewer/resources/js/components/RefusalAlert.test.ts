// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { failureOf, writeWords } from './RefusalAlert';

test('a refusal says what the CDR refused', () => {
    expect(writeWords(failureOf('forbidden:403'))).toBe('forbiddenWrite');
    expect(writeWords(failureOf('refused:422'))).toBe('refusedWrite');
});

test('a write without a clear answer never says that nothing changed', () => {
    for (const code of ['unreachable', 'unreadable', 'refused:500', 'refused:503']) {
        expect(writeWords(failureOf(code))).toBe('unconfirmedWrite');
    }
});

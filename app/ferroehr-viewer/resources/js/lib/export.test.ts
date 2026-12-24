// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { fileName } from './export';

test('a file is named as the answer names it, and an answer without a name is no file', () => {
    expect(fileName('attachment; filename="query-result-2026-12-23.csv"')).toBe('query-result-2026-12-23.csv');
    expect(fileName('attachment; filename="../x.csv"')).toBeNull();
    expect(fileName(null)).toBeNull();
});

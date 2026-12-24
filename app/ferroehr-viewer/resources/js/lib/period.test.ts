// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { savedBound } from './period';

test('a stored month the field cannot show stays the last day', () => {
    expect(savedBound('', '2027-03', null)).toBe('2027-03');
});

test('a day typed over a stored month replaces it', () => {
    expect(savedBound('2027-04-30', '2027-03', null)).toBe('2027-04-30');
});

test('an emptied day opens the period, and a period without a bound stays without', () => {
    expect(savedBound('', '2027-03-31', '2027-03-31')).toBe('');
    expect(savedBound('', null, null)).toBe('');
});

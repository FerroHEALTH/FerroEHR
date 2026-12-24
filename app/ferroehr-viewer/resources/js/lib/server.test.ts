// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { livenessOf } from './server';

const words = {
    answers: 'answers',
    down: 'down',
    refuses: 'answers {status}',
    unreadable: 'unreadable',
    silent: 'silent',
};
const failed = (kind: 'forbidden' | 'refused' | 'unreachable' | 'unreadable', status: number | null) =>
    livenessOf({ state: 'failed', failure: { kind, status } }, words);

test('a CDR that answers says so, up or down', () => {
    expect(livenessOf({ state: 'read', value: true }, words)).toBe('answers');
    expect(livenessOf({ state: 'read', value: false }, words)).toBe('down');
});

test('a refusal is an answer, and only a CDR nobody reached is silent', () => {
    expect(failed('refused', 503)).toBe('answers 503');
    expect(failed('forbidden', 403)).toBe('answers 403');
    expect(failed('unreadable', null)).toBe('unreadable');
    expect(failed('unreachable', null)).toBe('silent');
});

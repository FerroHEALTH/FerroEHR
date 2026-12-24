// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { afterEach, beforeEach, expect, test, vi } from 'vite-plus/test';

import { forgetPage, keepPage, pageFor, see } from './return';

const PAGE = '/patients/7d2f9a1c-5b3e-4c8d-9a01-3f6e2b7c4821/compositions?page=1';
const KEY = 'ferroehr_viewer_return';

const kept = new Map<string, string>();

beforeEach(() => {
    kept.clear();
    vi.useFakeTimers({ now: new Date('2026-12-23T10:00:00Z') });
    vi.stubGlobal('location', { origin: 'https://viewer.example.org' });
    vi.stubGlobal('sessionStorage', {
        getItem: (key: string) => kept.get(key) ?? null,
        setItem: (key: string, value: string) => kept.set(key, value),
        removeItem: (key: string) => kept.delete(key),
    });
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

/** An entry `user` left on `page`, as another script could have written it. */
const write = (page: unknown, user: unknown = 'one', ended: unknown = Date.now()) =>
    kept.set(KEY, JSON.stringify({ page, user, ended }));

test('nothing is kept while the session lives', () => {
    see(PAGE, 'one');
    expect(kept.size).toBe(0);
});

test('the same user comes back once', () => {
    see(PAGE, 'one');
    keepPage();
    expect(pageFor('one')).toBe(PAGE);
    expect(pageFor('one')).toBeNull();
});

test('another user comes back to nothing, and nothing is left for the first', () => {
    see(PAGE, 'one');
    keepPage();
    expect(pageFor('two')).toBeNull();
    expect(kept.size).toBe(0);
    expect(pageFor('one')).toBeNull();
});

test('a page is kept for a quarter of an hour', () => {
    see(PAGE, 'one');
    keepPage();
    vi.advanceTimersByTime(15 * 60 * 1000);
    expect(pageFor('one')).toBeNull();
    write(PAGE, 'one', Date.now() + 1000);
    expect(pageFor('one')).toBeNull();
});

test('a user who signs out does not come back', () => {
    see(PAGE, 'one');
    keepPage();
    forgetPage();
    expect(pageFor('one')).toBeNull();
    see(PAGE, 'one');
    forgetPage();
    keepPage();
    expect(kept.size).toBe(0);
});

test.each([
    'https://elsewhere.example/',
    '//elsewhere.example/',
    '/\\elsewhere.example',
    '/\t/elsewhere.example',
    'javascript:alert(1)',
    'patients',
    '/sign-in',
    '/session-expired?x=1',
    '/logout',
    `/${'a'.repeat(2048)}`,
    7,
    null,
])('%s is no page of this viewer', (page) => {
    write(page);
    expect(pageFor('one')).toBeNull();
});

test.each(['', 'text', '[]', 'null', '{}', '{"page":"/patients","user":"one"}'])('%s is no entry', (entry) => {
    kept.set(KEY, entry);
    expect(pageFor('one')).toBeNull();
});

test('a tab without storage signs in to the overview', () => {
    vi.stubGlobal('sessionStorage', {
        getItem: () => {
            throw new Error('denied');
        },
        setItem: () => {
            throw new Error('denied');
        },
        removeItem: () => undefined,
    });
    see(PAGE, 'one');
    keepPage();
    expect(pageFor('one')).toBeNull();
});

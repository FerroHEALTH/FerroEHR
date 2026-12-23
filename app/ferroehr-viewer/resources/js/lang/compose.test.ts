// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { expect, test } from 'vite-plus/test';

import { compose, type PageFile } from './compose';

const english = import.meta.glob<PageFile>('../pages/**/*.en.ts', { eager: true });
const dutch = import.meta.glob<PageFile>('../pages/**/*.nl.ts', { eager: true });

/** The words each file exports, by its page: the names of its parts, and the keys of its notices. */
function exported(files: Record<string, PageFile>) {
    return Object.fromEntries(
        Object.entries(files).map(([path, file]) => [
            path.replace(/\.(en|nl)\.ts$/, ''),
            { parts: Object.keys(file).sort(), notices: Object.keys(file.notices ?? {}).sort() },
        ]),
    );
}

test('every page has its words in both languages', () => {
    expect(Object.keys(english).length).toBeGreaterThan(0);
    expect(exported(dutch)).toEqual(exported(english));
});

test('a page adds its section, its name and its notices to the shell', () => {
    const words = compose(
        { nav: { console: 'Console' }, notices: {} },
        { 'Ward.en.ts': { ward: { title: 'Ward' }, nav: { ward: 'Ward' }, notices: { wardSaved: 'Saved.' } } },
    );
    expect(words).toEqual({
        nav: { console: 'Console', ward: 'Ward' },
        notices: { wardSaved: 'Saved.' },
        ward: { title: 'Ward' },
    });
});

test('two files that name one word are refused', () => {
    const shell = { nav: {}, notices: {} };
    expect(() => compose(shell, { 'A.en.ts': { ward: {} }, 'B.en.ts': { ward: {} } })).toThrow('B.en.ts: "ward"');
    expect(() => compose(shell, { 'A.en.ts': { nav: { ward: 'A' } }, 'B.en.ts': { nav: { ward: 'B' } } })).toThrow(
        'B.en.ts: nav: "ward"',
    );
});

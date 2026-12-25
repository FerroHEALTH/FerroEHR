// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readdirSync } from 'node:fs';
import { expect, test } from 'vite-plus/test';

import type { Answer } from '../e2e/answer.ts';
import { serves } from './served.ts';

const pages = new URL('../e2e/pages/', import.meta.url);

test('the stub CDR answers only what the CDR serves', async () => {
    const wrong: string[] = [];
    for (const file of readdirSync(pages).filter((name) => name.endsWith('.cdr.ts'))) {
        const { answers, controls = [] } = (await import(new URL(file, pages).href)) as {
            answers: Answer[];
            controls?: Answer[];
        };
        wrong.push(
            ...answers
                .filter(({ address }) => !serves(address.method, address.path))
                .map(({ asks }) => `${file}: ${asks}`),
            // What a test asks of the stub itself stands apart, where no CDR has an address.
            ...controls
                .filter(({ address }) => typeof address.path !== 'string' || !address.path.startsWith('/stub/'))
                .map(({ asks }) => `${file}: ${asks}`),
        );
    }
    expect(wrong.join('\n'), 'answers at an address the CDR does not serve').toBe('');
});

test('an address below the wrong base is not served', () => {
    expect(serves('GET', 'extensions/v1/admin/restriction')).toBe(true);
    expect(serves('GET', 'openehr/v1/admin/restriction')).toBe(false);
    expect(serves('GET', /extensions\/v1\/ehr\/[0-9a-f-]+\/access_log/)).toBe(true);
    expect(serves('GET', /openehr\/v1\/ehr\/[0-9a-f-]+\/access_log/)).toBe(false);
});

test('an address served for one method is not served for another', () => {
    expect(serves('POST', 'openehr/v1/query/aql')).toBe(true);
    expect(serves('DELETE', 'openehr/v1/query/aql')).toBe(false);
});

test('an identifier takes any one segment, and never none or two', () => {
    expect(serves('GET', 'openehr/v1/definition/template/adl1.4/Vital%20signs')).toBe(true);
    expect(serves('GET', 'openehr/v1/definition/template/adl1.4/')).toBe(false);
    expect(serves('GET', 'openehr/v1/definition/template/adl1.4/a/b/c')).toBe(false);
});

test('a route outside the document is served when the list names it', () => {
    expect(serves('GET', '.well-known/smart-configuration')).toBe(true);
    expect(serves('GET', '/management/health')).toBe(true);
    expect(serves('GET', '/management/nothing')).toBe(false);
});

test('a pattern of two routes is refused', () => {
    expect(() => serves('GET', /openehr\/v1\/ehr\/[0-9a-f-]+\/directory(?:\/[^/]+)?/)).toThrow('answers two routes');
});

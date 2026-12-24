// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The addresses the server under this console serves, which its stub answers and no others. A stub
// that answers an address the server does not serve hides a page that never works. `served.rs` holds
// the Rust suite to the same two files. No specification governs this: our own test design.
//
// To use it in another console, change DOCUMENT and ROOT and write its own `beside.txt`.

import { readFileSync } from 'node:fs';

/** The server's own OpenAPI document, which its suite holds against what it serves. */
const DOCUMENT = new URL('../../../ferroehr-rest/tests/it/snapshots/served-openapi.json', import.meta.url);

/** The root the stub's addresses are below, unless they open with a slash. */
const ROOT = '/ferroehr/rest/';

/** The operations a path of an OpenAPI document may hold (OpenAPI 3.1, Path Item Object). */
const METHODS = new Set(['get', 'put', 'post', 'delete', 'options', 'head', 'patch', 'trace']);

/** One route: its method and the segments of its path. */
type Route = { method: string; segments: string[] };

const { paths } = JSON.parse(readFileSync(DOCUMENT, 'utf8')) as { paths: Record<string, Record<string, unknown>> };

/** The served routes: the document's, and those of `beside.txt`. */
const routes: Route[] = [
    ...Object.entries(paths).flatMap(([path, item]) =>
        Object.keys(item)
            .filter((name) => METHODS.has(name))
            .map((name) => ({ method: name.toUpperCase(), segments: path.split('/') })),
    ),
    ...readFileSync(new URL('beside.txt', import.meta.url), 'utf8')
        .split('\n')
        .filter((line) => line !== '' && !line.startsWith('#'))
        .map((line) => {
            const [method = '', path = ''] = line.split(' ');
            return { method, segments: path.split('/') };
        }),
];

/** Whether a route of `method` has the segments `asked`, each as `same` compares it with a literal one. */
function some(method: string, asked: string[], same: (part: string, literal: string) => boolean): boolean {
    return routes.some(
        (route) =>
            route.method === method &&
            route.segments.length === asked.length &&
            route.segments.every((segment, index) => {
                const part = asked[index] ?? '';
                return segment.startsWith('{') ? part !== '' : same(part, segment);
            }),
    );
}

/**
 * Whether the server serves `method` on `address`: a path as the stub writes it, or the pattern of
 * one, whose segments are parted by `\/`. A pattern names one route: one with a group around a `\/` is
 * an error, since it would answer two.
 */
export function serves(method: string, address: string | RegExp): boolean {
    if (typeof address === 'string') {
        const path = address.startsWith('/') ? address : ROOT + address;
        return some(method, path.split('/'), (part, literal) => part === literal);
    }
    const parts = address.source.split('\\/');
    const below = parts[0] === '' ? parts : [...ROOT.split('/').slice(0, -1), ...parts];
    const patterns = new Map(below.map((part) => [part, segment(part, address)]));
    return some(method, below, (part, literal) => patterns.get(part)?.test(literal) ?? false);
}

/** The pattern of one whole segment of `address`. */
function segment(part: string, address: RegExp): RegExp {
    try {
        return new RegExp(`^(?:${part})$`);
    } catch {
        throw new Error(`${String(address)} answers two routes: write one answer for each`);
    }
}

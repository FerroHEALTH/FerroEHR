// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The FerroEHR CDR the screens read, on loopback in CI only. What it answers stands in
// `pages/<page>.cdr.ts`, one file per page, which it finds by their names: each read is answered
// with the invented fixture under `tests/fixtures/cdr/`, the same documents the Rust suite reads as
// the `openehr-its` types, so every answer is one the CDR could give. This file holds the server and
// its accounts. No specification governs the stub itself: our own test design.

import { readdirSync } from 'node:fs';
import { createServer, type IncomingMessage } from 'node:http';

import { answered, fixture, json, type Answer, type Asked, type Filed, type Reply } from './answer.ts';

/** Where the CDR listens; the viewer's `[cdr]` names the same root. */
const BASE = 'http://127.0.0.1:18080';

/** The product root every path is under. */
const ROOT = '/ferroehr/rest/';

/** The full status document of the CDR's management surface, on the API's origin. */
const MANAGEMENT_STATUS = '/management/status';

/** The query endpoint, below the root. */
const AQL = 'openehr/v1/query/aql';

/** The sign-in check of a CDR account, which every account passes. */
const SIGN_IN_CHECK = 'GET openehr/v1/definition/template/adl1.4';

/** The answers of every page file. */
const filed: Filed[] = [];
const pages = new URL('./pages/', import.meta.url);
for (const file of readdirSync(pages).filter((name) => name.endsWith('.cdr.ts'))) {
    const { answers } = (await import(new URL(file, pages).href)) as { answers: Answer[] };
    filed.push(...answers.map((answer) => ({ ...answer, file })));
}

/**
 * The CDR account a Basic request names, or none. Two invented accounts draw the overview's other
 * states: `synthetic-empty` reads a CDR that holds nothing, and `synthetic-refused` has every read
 * but the sign-in check refused.
 */
function account(request: IncomingMessage): string | null {
    const header = request.headers.authorization ?? '';
    if (!header.startsWith('Basic ')) return null;
    const decoded = Buffer.from(header.slice('Basic '.length), 'base64').toString('utf8');
    return decoded.slice(0, Math.max(0, decoded.indexOf(':')));
}

/** The body of `request`, read whole. */
async function body(request: IncomingMessage): Promise<string> {
    const chunks: Buffer[] = [];
    for await (const chunk of request) chunks.push(chunk as Buffer);
    return Buffer.concat(chunks).toString('utf8');
}

/** The request as an answer reads it, or null for a path outside the product root. */
async function asked(request: IncomingMessage, url: URL): Promise<Asked | null> {
    const text = await body(request);
    if (!url.pathname.startsWith(ROOT)) return null;
    const method = request.method ?? 'GET';
    const below = url.pathname.slice(ROOT.length);
    const query =
        method === 'POST' && below === AQL
            ? (JSON.parse(text) as { q: string; query_parameters?: Record<string, string> })
            : null;
    return {
        method,
        below,
        parts: [],
        search: url.searchParams,
        accept: request.headers.accept ?? '',
        body: text,
        aql: query && { q: query.q, parameters: query.query_parameters ?? {} },
    };
}

/** What `who` is answered whatever it asks, or null for an account that reads the invented CDR. */
function accountReply(who: string | null, one: Asked): Reply | null {
    if (`${one.method} ${one.below}` === SIGN_IN_CHECK) return null;
    if (who === 'synthetic-refused') return json({ message: 'the stub CDR refuses this account' }, 503);
    if (who !== 'synthetic-empty' || one.below === 'status') return null;
    if (one.aql) return json({ columns: [{ name: 'count' }], rows: [[0]] });
    return json(one.below === 'extensions/v1/admin/patient-list' ? { patients: [], total: 0 } : []);
}

/** The reply to `request`. */
async function reply(request: IncomingMessage): Promise<Reply> {
    const url = new URL(request.url ?? '/', BASE);
    if (request.method === 'GET' && url.pathname === '/up') return { status: 204 };
    if (request.method === 'GET' && url.pathname === MANAGEMENT_STATUS) return fixture('full-status.json');
    const one = await asked(request, url);
    const nothing = json({ message: 'the stub CDR has no such read' }, 404);
    if (!one) return nothing;
    return accountReply(account(request), one) ?? answered(filed, one) ?? nothing;
}

const server = createServer((request, response) => {
    void reply(request)
        .catch((error: unknown) => json({ message: `the stub CDR failed: ${String(error)}` }, 500))
        .then(({ status = 200, type = 'application/json', headers = {}, body: sent }) => {
            // The page shows a failed read, and the run's log says which file to mend.
            if (status === 500) console.error(`${request.method} ${request.url}: ${String(sent)}`);
            response.writeHead(status, {
                ...(sent === undefined ? {} : { 'content-type': type }),
                'cache-control': 'no-store',
                ...headers,
            });
            response.end(sent);
        });
});

server.listen(Number(new URL(BASE).port), '127.0.0.1');

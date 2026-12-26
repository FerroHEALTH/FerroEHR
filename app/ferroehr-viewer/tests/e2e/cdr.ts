// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The FerroEHR CDR the screens read, on loopback in CI only. What it answers stands in
// `pages/<page>.cdr.ts`, one file per page, which it finds by their names: each read is answered
// with the invented fixture under `tests/fixtures/cdr/`, the same documents the Rust suite reads as
// the `openehr-its` types, so every answer is one the CDR could give. This file holds the server and
// its accounts. No specification governs the stub itself: our own test design.

import { roleReply } from './roles.ts';

import { readdirSync, readFileSync } from 'node:fs';
import { createServer, type IncomingMessage } from 'node:http';

import { answered, json, problem, type Answer, type Asked, type Filed, type Reply } from './answer.ts';
import { serves } from '../served/served.ts';

/** Where the CDR listens; the viewer's `[cdr]` names the same root. */
const BASE = 'http://127.0.0.1:18080';

/** The product root every path is under. */
const ROOT = '/ferroehr/rest/';

/** The address of a CDR that mounts none of its management endpoints (`playwright.config.ts`). */
const CLOSED = '/closed/';

/** The query endpoint, below the root. */
const AQL = 'openehr/v1/query/aql';

/** The sign-in check of a CDR account, which every account passes. */
const SIGN_IN_CHECK = 'GET openehr/v1/definition/template/adl1.4';

/** The expansion a terminology server answers, which stands on this listener beside the CDR (FHIR R4B). */
const EXPAND = '/r4b/ValueSet/$expand';

/** What a test asks of the stub itself stands below this path, which no CDR serves. */
const STUB = '/stub/';

/** The answers of every page file, and what its test asks of the stub. */
const filed: Filed[] = [];
const controlled: Filed[] = [];
const pages = new URL('./pages/', import.meta.url);
for (const file of readdirSync(pages).filter((name) => name.endsWith('.cdr.ts'))) {
    const { answers, controls = [] } = (await import(new URL(file, pages).href)) as {
        answers: Answer[];
        controls?: Answer[];
    };
    filed.push(...answers.map((answer) => ({ ...answer, file })));
    controlled.push(...controls.map((answer) => ({ ...answer, file })));
}

/**
 * The CDR account a Basic request names, or none. Three invented accounts draw other states:
 * `synthetic-empty` reads a CDR that holds nothing, `synthetic-refused` has every read but the
 * sign-in check refused, and `synthetic-no-role` lacks the site's admin role.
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

/** The one value of the header `name`, or empty. */
function header(request: IncomingMessage, name: string): string {
    const value = request.headers[name];
    return typeof value === 'string' ? value : '';
}

/** The request as an answer reads it. */
async function asked(request: IncomingMessage, url: URL): Promise<Asked> {
    const text = await body(request);
    const method = request.method ?? 'GET';
    const below = url.pathname.startsWith(ROOT) ? url.pathname.slice(ROOT.length) : url.pathname;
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
        ifMatch: request.headers['if-match'] ?? '',
        lifecycle:
            /^lifecycle_state\.code_string="(\d+)"$/.exec(String(request.headers['openehr-version'] ?? ''))?.[1] ?? '',
        purpose: header(request, 'x-purpose-of-use'),
        reason: header(request, 'x-access-reason'),
        body: text,
        aql: query && { q: query.q, parameters: query.query_parameters ?? {} },
    };
}

/** The reads that need the CDR's admin role. */
const ADMIN_READS = new Set(['extensions/v1/admin/access-log', 'extensions/v1/admin/retention/policy']);

/** What `who` is answered whatever it asks, or null for an account that reads the invented CDR. */
function accountReply(who: string | null, one: Asked): Reply | null {
    // The sandbox band stands on every page of either account, and counts from this document.
    if (one.below === '/management/status') return null;
    if (`${one.method} ${one.below}` === SIGN_IN_CHECK) return null;
    if (who === 'synthetic-refused') return json({ message: 'the stub CDR refuses this account' }, 503);
    if (who === 'synthetic-no-role' && ADMIN_READS.has(one.below)) {
        return problem({
            type: 'about:blank',
            title: 'Forbidden',
            status: 403,
            detail: "operation requires the 'Records administrator' role",
            required_role: 'Records administrator',
            roles: ['CLINICIAN'],
        });
    }
    // An empty CDR holds no record; its status and its management surface answer as any other's.
    if (who !== 'synthetic-empty' || one.below === 'status' || one.below.startsWith('/')) return null;
    if (one.aql) return json({ columns: [{ name: 'count' }], rows: [[0]] });
    return json(one.below === 'extensions/v1/admin/patient-list' ? { patients: [], total: 0 } : []);
}

/**
 * Whether `one` queries a record without naming its EHR in the header. A CDR reads that as a query
 * over the population, which leaves out a record that is not queryable (ITS-REST 1.1.0
 * docs/query/Request.md, RM EHR_STATUS).
 */
function unscoped(request: IncomingMessage, { aql }: Asked): boolean {
    return (aql?.q.includes('$ehr_id') ?? false) && request.headers['openehr-ehr-id'] !== aql?.parameters.ehr_id;
}

/** The members of a problem every request receives (RFC 9457 §3.1). */
const PROBLEM = new Set(['type', 'title', 'status', 'detail', 'instance']);

/**
 * `sent` as a CDR answers it to a request that does not prefer the representation: a problem without
 * its extension members, the code of a refusal among them (ITS-REST 1.1.0 overview,
 * Requests_and_responses.md).
 */
function asPreferred(request: IncomingMessage, sent: Reply): Reply {
    if (sent.type !== 'application/problem+json' || header(request, 'prefer') === 'return=representation') return sent;
    const problem = JSON.parse(String(sent.body)) as Record<string, unknown>;
    return {
        ...sent,
        body: JSON.stringify(Object.fromEntries(Object.entries(problem).filter(([name]) => PROBLEM.has(name)))),
    };
}

/** The reply to `request`. */
async function reply(request: IncomingMessage): Promise<Reply> {
    const url = new URL(request.url ?? '/', BASE);
    if (request.method === 'GET' && url.pathname === '/up') return { status: 204 };
    if (url.pathname.startsWith(CLOSED)) return json({ message: 'the CDR mounts no such endpoint' }, 404);
    if (request.method === 'POST' && url.pathname === EXPAND) {
        const roles = new URL('../fixtures/terminology/care-roles.json', import.meta.url);
        return { type: 'application/fhir+json', body: readFileSync(roles) };
    }
    const one = await asked(request, url);
    if (one.below.startsWith(STUB)) {
        return answered(controlled, one) ?? json({ message: 'the stub has no such handle' }, 404);
    }
    if (!serves(one.method, one.below)) {
        return json({ message: `the CDR serves no ${one.method} ${one.below}` }, 500);
    }
    return (
        accountReply(account(request), one) ??
        roleReply(account(request), one) ??
        (unscoped(request, one) ? json({ q: one.aql?.q, columns: [], rows: [] }) : null) ??
        answered(filed, one) ??
        json({ message: 'the stub CDR has no such read' }, 404)
    );
}

const server = createServer((request, response) => {
    void reply(request)
        .then((sent) => asPreferred(request, sent))
        .catch((error: unknown) => json({ message: `the stub CDR failed: ${String(error)}` }, 500))
        .then(async ({ status = 200, type = 'application/json', headers = {}, body: sent, rest }) => {
            // The page shows a failed read, and the run's log says which file to mend.
            if (status === 500) console.error(`${request.method} ${request.url}: ${String(sent)}`);
            response.writeHead(status, {
                ...(sent === undefined ? {} : { 'content-type': type }),
                'cache-control': 'no-store',
                ...headers,
            });
            if (rest === undefined) {
                response.end(sent);
                return;
            }
            response.write(sent ?? '');
            response.end(await rest);
        });
});

server.listen(Number(new URL(BASE).port), '127.0.0.1');

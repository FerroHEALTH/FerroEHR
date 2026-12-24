// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// How a page's `pages/<page>.cdr.ts` says what the stub CDR answers it. A page file exports
// `answers`, a list of the reads and writes that page alone makes, and may export `controls`, what its
// test asks of the stub itself below `/stub/`; `cdr.ts` finds the files and asks them before the
// answers several pages share. No specification governs the stub: our own test design.

import { readFileSync } from 'node:fs';

const fixtures = new URL('../fixtures/cdr/', import.meta.url);

/** One request of the viewer, as an answer reads it. */
export type Asked = {
    method: string;
    /**
     * The path below the product root, still percent-encoded; for a request outside it, such as the
     * management surface, the whole path with its leading `/`.
     */
    below: string;
    /** What the answer's pattern captured of the path, percent-decoded. */
    parts: string[];
    search: URLSearchParams;
    accept: string;
    /** The `If-Match` value as it was sent, or empty. */
    ifMatch: string;
    /** The lifecycle state's code the `openehr-version` header names, or empty. */
    lifecycle: string;
    /** The purpose of use and the reason the request declares, as they were sent, or empty. */
    purpose: string;
    reason: string;
    body: string;
    /** The AQL text and its parameters, of a `POST` to the query endpoint alone. */
    aql: { q: string; parameters: Record<string, string> } | null;
};

/** What the CDR sends back; `200` and JSON unless it says otherwise. */
export type Reply = {
    status?: number;
    type?: string;
    headers?: Record<string, string>;
    body?: string | Buffer;
    /** The rest of a streamed answer, sent when the page's test lets it go. */
    rest?: Promise<string>;
};

/** One request a page makes and its answer. */
export type Answer = {
    /** The request in words, for the message when two files answer it. */
    asks: string;
    /** The method and the path it answers, which `served.test.ts` holds against what the CDR serves. */
    address: { method: string; path: string | RegExp };
    /** What the path captured when this answers `asked`, or null when it does not. */
    takes: (asked: Asked) => string[] | null;
    reply: Reply | ((asked: Asked) => Reply);
};

/** The invented fixture `name` under `tests/fixtures/cdr/`, as it is stored. */
export function fixture(name: string, status = 200): Reply {
    return { status, body: readFileSync(new URL(name, fixtures)) };
}

/** The invented fixture `name`, parsed, for an answer that narrows or dates it. */
export function read<T>(name: string): T {
    return JSON.parse(readFileSync(new URL(name, fixtures), 'utf8')) as T;
}

/** `value` as the JSON body of an answer. */
export function json(value: unknown, status = 200): Reply {
    return { status, body: JSON.stringify(value) };
}

/** The lifecycle states a version may have, by code, as the openEHR terminology names them. */
const STATES: Record<string, string> = {
    '532': 'complete',
    '553': 'incomplete',
    '800': 'inactive',
    '801': 'abandoned',
};

/** The `lifecycle_state` of a version in the state `code` (RM common, `ORIGINAL_VERSION`). */
export function lifecycleState(code: string) {
    return {
        _type: 'DV_CODED_TEXT',
        value: STATES[code] ?? code,
        defining_code: {
            _type: 'CODE_PHRASE',
            terminology_id: { _type: 'TERMINOLOGY_ID', value: 'openehr' },
            code_string: code,
        },
    };
}

/** The version of `data` in the state `code`, as far as a form reads its envelope. */
export function versionIn(code: string, data: unknown): Reply {
    return json({ _type: 'ORIGINAL_VERSION', lifecycle_state: lifecycleState(code), data });
}

/** `members` as the problem body of a refusal (RFC 9457); `cdr.ts` keeps its extension members for a request that asks for them. */
export function problem(members: { status: number; title: string; [member: string]: unknown }): Reply {
    return { status: members.status, type: 'application/problem+json', body: JSON.stringify(members) };
}

/** A write the CDR took, answered without a body. */
export const done: Reply = { status: 204 };

/** The answer to `method` on `path`, as `below` gives it: the path itself, or a pattern of the whole of it. */
function on(method: string, path: string | RegExp, reply: Answer['reply']): Answer {
    return {
        asks: `${method} ${String(path)}`,
        address: { method, path },
        takes: (asked) => {
            if (asked.method !== method) return null;
            if (typeof path === 'string') return asked.below === path ? [] : null;
            const found = path.exec(asked.below);
            return found?.[0] === asked.below ? found.slice(1).map((part) => decodeURIComponent(part ?? '')) : null;
        },
        reply,
    };
}

export const get = (path: string | RegExp, reply: Answer['reply']) => on('GET', path, reply);
export const post = (path: string | RegExp, reply: Answer['reply']) => on('POST', path, reply);
export const put = (path: string | RegExp, reply: Answer['reply']) => on('PUT', path, reply);
export const remove = (path: string | RegExp, reply: Answer['reply']) => on('DELETE', path, reply);

/**
 * The answer to the queries `when` keeps, by their AQL text. Name what this page's query alone says,
 * since two files that keep one query are a failure.
 */
export function aql(asks: string, when: (q: string) => boolean, reply: Answer['reply']): Answer {
    return {
        asks: `the query ${asks}`,
        address: { method: 'POST', path: 'openehr/v1/query/aql' },
        takes: (asked) => (asked.aql && when(asked.aql.q) ? [] : null),
        reply,
    };
}

/** The page files' answers, each with the file it comes from. */
export type Filed = Answer & { file: string };

/**
 * The reply of the one page file that answers `asked`, or null when none does. Two answers to one
 * request are a `500` that names both, so the order of the files never decides what a page reads.
 */
export function answered(filed: readonly Filed[], asked: Asked): Reply | null {
    const taken = filed.flatMap((one) => {
        const parts = one.takes(asked);
        return parts ? [{ one, parts }] : [];
    });
    const [first] = taken;
    if (!first) return null;
    if (taken.length > 1) {
        const named = taken.map(({ one }) => `${one.file} (${one.asks})`).join(' and ');
        return json({ message: `the stub CDR has two answers to one request: ${named}` }, 500);
    }
    const { reply } = first.one;
    return typeof reply === 'function' ? reply({ ...asked, parts: first.parts }) : reply;
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The OpenID Provider the screens sign in at, on loopback in CI only. It signs a synthetic
// user in at once: `/authorize` answers with a code, `/token` with an ID Token signed by an
// ECDSA P-256 key made for the run (OpenID Connect Core 1.0 §3.1.2.5 and §3.1.3.3), and
// `/jwks.json` publishes the key (RFC 7517 §5). No specification governs the stub itself: our own
// test design.

import { createHash, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { createServer, type ServerResponse } from 'node:http';

/** Where the provider listens; the viewer's `[oidc]` names the same address. */
const ISSUER = 'http://127.0.0.1:18090';

/** The scopes the user is granted: one of each kind Your access puts in words, and one the CDR gives no meaning. */
const SCOPE =
    'openid offline_access launch/patient user/composition-*.cruds user/template-*.rs user/aql-org.example.vitals::latest_blood_pressure.rs user/*.rs';

const { privateKey, publicKey } = generateKeyPairSync('ec', { namedCurve: 'P-256' });
const KID = 'screens';

/** A sign-in the provider answered at `/authorize` and not yet at `/token`. */
type Pending = { clientId: string; nonce: string; challenge: string };

const pending = new Map<string, Pending>();

const base64url = (bytes: Buffer | string) => Buffer.from(bytes).toString('base64url');

/** `claims` as a JWS Compact Serialization signed with ES256 (RFC 7518 §3.4). */
function signed(claims: Record<string, unknown>): string {
    const input = `${base64url(JSON.stringify({ alg: 'ES256', typ: 'JWT', kid: KID }))}.${base64url(JSON.stringify(claims))}`;
    const signature = sign('sha256', Buffer.from(input), { key: privateKey, dsaEncoding: 'ieee-p1363' });
    return `${input}.${base64url(signature)}`;
}

function json(response: ServerResponse, status: number, body: unknown) {
    response.writeHead(status, { 'content-type': 'application/json', 'cache-control': 'no-store' });
    response.end(JSON.stringify(body));
}

function redirect(response: ServerResponse, location: string) {
    response.writeHead(302, { location });
    response.end();
}

const server = createServer((request, response) => {
    const url = new URL(request.url ?? '/', ISSUER);
    if (request.method === 'GET' && url.pathname === '/jwks.json') {
        json(response, 200, { keys: [{ ...publicKey.export({ format: 'jwk' }), kid: KID, alg: 'ES256', use: 'sig' }] });
        return;
    }
    if (request.method === 'GET' && url.pathname === '/authorize') {
        const query = url.searchParams;
        const target = query.get('redirect_uri');
        const state = query.get('state');
        if (!target || !state || query.get('code_challenge_method') !== 'S256') {
            json(response, 400, { error: 'invalid_request' });
            return;
        }
        const code = base64url(randomBytes(24));
        pending.set(code, {
            clientId: query.get('client_id') ?? '',
            nonce: query.get('nonce') ?? '',
            challenge: query.get('code_challenge') ?? '',
        });
        const back = new URL(target);
        back.searchParams.set('code', code);
        back.searchParams.set('state', state);
        redirect(response, back.href);
        return;
    }
    if (request.method === 'POST' && url.pathname === '/token') {
        let body = '';
        request.on('data', (chunk: Buffer) => (body += chunk.toString()));
        request.on('end', () => {
            const form = new URLSearchParams(body);
            const sign_in = pending.get(form.get('code') ?? '');
            pending.delete(form.get('code') ?? '');
            const verifier = form.get('code_verifier') ?? '';
            // RFC 7636 §4.6: the verifier hashes to the challenge `/authorize` received.
            if (!sign_in || base64url(createHash('sha256').update(verifier).digest()) !== sign_in.challenge) {
                json(response, 400, { error: 'invalid_grant' });
                return;
            }
            const now = Math.floor(Date.now() / 1000);
            json(response, 200, {
                access_token: base64url(randomBytes(32)),
                token_type: 'Bearer',
                expires_in: 3600,
                scope: SCOPE,
                id_token: signed({
                    iss: ISSUER,
                    sub: 'screens-user',
                    aud: sign_in.clientId,
                    iat: now,
                    exp: now + 300,
                    nonce: sign_in.nonce,
                    name: 'Sam Example',
                    email: 'sam@example.org',
                }),
            });
        });
        return;
    }
    if (request.method === 'POST' && url.pathname === '/revoke') {
        response.writeHead(200);
        response.end();
        return;
    }
    if (request.method === 'GET' && url.pathname === '/end-session') {
        redirect(response, url.searchParams.get('post_logout_redirect_uri') ?? 'http://127.0.0.1:8000/signed-out');
        return;
    }
    if (request.method === 'GET' && url.pathname === '/up') {
        response.writeHead(204);
        response.end();
        return;
    }
    json(response, 404, { error: 'not_found' });
});

server.listen(Number(new URL(ISSUER).port), '127.0.0.1');

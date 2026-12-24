// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

import { fill } from '@/lib/format';
import type { Part } from '@/types/view';

/** The CDR's readiness with each indicator (`ferrohealth_health::document::Readiness`). */
export type Readiness = {
    state: 'up' | 'degraded' | 'down';
    phase: 'booting' | 'serving' | 'draining';
    indicators: { name: string; state: 'up' | 'degraded' | 'down'; detail?: string | null }[];
};

/** The CDR's build (`cdr::server::Build`). */
export type ServerBuild = {
    version: string;
    commit: string;
    built: string;
    rustc: string;
    specProfile: string;
    spec: { itsRest: string; aql: string; rm: string };
};

/**
 * What the read of the CDR's status says of whether it answers: a status it refuses the read with is an
 * answer, and only a read without one may say that it does not answer.
 */
export function livenessOf(
    live: Part<boolean>,
    words: { answers: string; down: string; refuses: string; unreadable: string; silent: string },
): string {
    if (live.state === 'read') return live.value ? words.answers : words.down;
    const { status, kind } = live.failure;
    if (status !== null) return fill(words.refuses, { status });
    return kind === 'unreadable' ? words.unreadable : words.silent;
}

/** The tone of a readiness state, the CDR's or one indicator's. */
export const stateTone: Record<Readiness['state'], Tone> = { up: 'ok', degraded: 'warn', down: 'bad' };

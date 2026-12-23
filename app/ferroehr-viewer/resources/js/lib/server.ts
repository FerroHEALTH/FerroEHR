// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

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

/** The tone of a readiness state, the CDR's or one indicator's. */
export const stateTone: Record<Readiness['state'], Tone> = { up: 'ok', degraded: 'warn', down: 'bad' };

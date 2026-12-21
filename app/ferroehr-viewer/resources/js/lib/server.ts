// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

import type { Readiness } from '@/types/view';

/** The tone of a readiness state, the CDR's or one indicator's. */
export const stateTone: Record<Readiness['state'], Tone> = { up: 'ok', degraded: 'warn', down: 'bad' };

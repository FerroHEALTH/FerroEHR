// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

/** An `AuditEvent.action` (`cdr::audit::Action`). */
export type Action = 'C' | 'R' | 'U' | 'D' | 'E';

/** An `AuditEvent.outcome` (`cdr::audit::Outcome`). */
export type Outcome = '0' | '4' | '8' | '12';

/** The tone each outcome draws in. */
export const tones: Record<Outcome, Tone> = { '0': 'ok', '4': 'warn', '8': 'bad', '12': 'bad' };

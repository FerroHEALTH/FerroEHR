// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { Tone } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import type { Qualifier, Standing, Validity } from '@/types/view';

/** The tone each standing of a grant takes. */
export const standingTone: Record<Standing, Tone> = { inForce: 'ok', planned: 'info', ended: 'neutral', never: 'warn' };

/** A qualifier as the policy writes it: its code, `=`, and its text. */
export function written(qualifier: Qualifier): string {
    return `${qualifier.code}=${qualifier.text}`;
}

/** Words for a validity: both bounds, one open bound, or none at all. */
export function useValidity(): (validity: Validity) => string {
    const t = useViewerMessages().grants;
    const { day: written } = useRecorded();
    return ({ lower, upper }) => {
        if (lower && upper) return fill(t.range, { from: written(lower), until: written(upper) });
        if (lower) return fill(t.from, { date: written(lower) });
        if (upper) return fill(t.until, { date: written(upper) });
        return t.always;
    };
}

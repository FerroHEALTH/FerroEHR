// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat, type Tone } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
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
    const { date } = useFormat();
    return ({ lower, upper }) => {
        if (lower && upper) return fill(t.range, { from: date(lower), until: date(upper) });
        if (lower) return fill(t.from, { date: date(lower) });
        if (upper) return fill(t.until, { date: date(upper) });
        return t.always;
    };
}

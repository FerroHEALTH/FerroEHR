// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Qualifier, Validity } from '@/types/view';

/** A qualifier as the policy writes it: its code, `=`, and its text. */
export function written(qualifier: Qualifier): string {
    return `${qualifier.code}=${qualifier.text}`;
}

/** Words for a validity: both bounds, one open bound, or none at all. */
export function useValidity(): (validity: Validity) => string {
    const t = useViewerMessages().access;
    const { date } = useFormat();
    return ({ lower, upper }) => {
        if (lower && upper) return fill(t.range, { from: date(lower), until: date(upper) });
        if (lower) return fill(t.from, { date: date(lower) });
        if (upper) return fill(t.until, { date: date(upper) });
        return t.always;
    };
}

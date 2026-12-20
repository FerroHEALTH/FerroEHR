// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { dateWriter, useLocale, utcDay } from '@ferrohealth/ui';
import { usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Order, Problem } from '@/types/view';

/**
 * A partial date as a page writes it: a whole day, a month or a year (the partial dates a
 * `DV_DATE_TIME` admits), and any other text as it is.
 */
export function usePartialDate(): (value: string) => string {
    const locale = useLocale();
    const { preferences } = usePage().props;
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    return (value) => {
        const whole = /^(\d{4}-\d{2}-\d{2})/.exec(value);
        if (whole?.[1]) return day.date(utcDay(whole[1]));
        const month = /^(\d{4})-(\d{2})$/.exec(value);
        if (month?.[1] && month[2]) {
            const at = new Date(Date.UTC(Number(month[1]), Number(month[2]) - 1, 1));
            return new Intl.DateTimeFormat(locale, { month: 'short', year: 'numeric', timeZone: 'UTC' }).format(at);
        }
        return value;
    };
}

/** The onset of a problem after "Since", written as a partial date. */
export function useOnset(): (value: string) => string {
    const t = useViewerMessages().summary;
    const partial = usePartialDate();
    return (value) =>
        /^\d{4}(-\d{2})?$|^\d{4}-\d{2}-\d{2}/.test(value) ? fill(t.since, { date: partial(value) }) : value;
}

/** Whether a problem is active: no date of resolution is recorded for it. */
export function isActiveProblem(problem: Problem): boolean {
    return problem.resolved === null;
}

/** Whether an order is active at `now`: it has no stop, or its stop is still ahead. */
export function isActiveOrder(order: Order, now: string): boolean {
    return order.stop === null || Date.parse(order.stop) > Date.parse(now);
}

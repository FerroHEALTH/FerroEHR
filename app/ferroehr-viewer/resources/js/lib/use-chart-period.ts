// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useFormat, useLocale, type ChartCardProps, type ChartPoint } from '@ferrohealth/ui';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { inPeriod, periodsOf } from '@/lib/chart-period';
import { counted } from '@/lib/format';

/** What a chart over time draws of its points, and the choice of the period it draws. */
export type ChartPeriodView = {
    /** The points in the period, oldest first. */
    points: readonly ChartPoint[];
    /** How many older points the chart does not show, for the line under it; empty for none. */
    older: string;
    /** Whether the points span more than a year, so that a day on the axis needs its year. */
    overYears: boolean;
    /** The choice, for `ChartCard`; nothing where there is one period alone. */
    choice: Pick<ChartCardProps, 'periods' | 'period' | 'onPeriodChange'>;
};

/** The period of a chart whose `points`, oldest first, hold an RFC 3339 instant at `xKey`. */
export function useChartPeriod(points: readonly ChartPoint[], xKey: string): ChartPeriodView {
    const t = useViewerMessages().chartPeriod;
    const locale = useLocale();
    const { number } = useFormat();
    const [picked, setPicked] = useState<string | null>(null);
    const moments = points.map((point) => Date.parse(String(point[xKey])));
    const { offered, opening } = periodsOf(moments);
    // A period picked on other points may not be one of these.
    const period = offered.find((candidate) => String(candidate) === picked) ?? opening;
    const held = inPeriod(moments, period);
    const older = points.length - held;
    const span = (moments.at(-1) ?? 0) - (moments[older] ?? 0);
    return {
        points: points.slice(older),
        older: older > 0 ? counted(locale, older, t.older, number(older)) : '',
        overYears: span > 365 * 86_400_000,
        choice:
            offered.length > 1
                ? {
                      periods: offered.map((candidate) => ({ value: String(candidate), label: t.names[candidate] })),
                      period: String(period),
                      onPeriodChange: setPicked,
                  }
                : {},
    };
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ChartCard, type ChartPoint, type ChartSeries } from '@ferrohealth/ui';

import { useChartPeriod } from '@/lib/use-chart-period';
import { useRecorded } from '@/lib/use-recorded';

/**
 * The values of a query over time: straight lines with a mark at every value, opened on the period
 * that holds the latest ones. `data` is oldest first with an instant at `xKey`, and `recorded` has the
 * text each instant was recorded as. `summary` speaks of all of `data`; what the period leaves out is
 * added to it.
 */
export function MeasuredChart({
    title,
    data,
    xKey,
    series,
    summary,
    recorded,
}: Readonly<{
    title: string;
    data: readonly ChartPoint[];
    xKey: string;
    series: readonly ChartSeries[];
    summary: string;
    recorded: ReadonlyMap<string, string>;
}>) {
    const { day, dayMonth, written } = useRecorded();
    const period = useChartPeriod(data, xKey);
    return (
        <ChartCard
            title={title}
            kind="line"
            data={period.points}
            xKey={xKey}
            series={series}
            summary={[summary, period.older].filter(Boolean).join(' ')}
            timeAxis={{
                tick: (at) => (period.overYears ? day : dayMonth)(recorded.get(at) ?? at),
                point: (at) => written(recorded.get(at) ?? at),
            }}
            {...period.choice}
        />
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ChartCard, useLocale, type ChartPoint, type ChartSeries } from '@ferrohealth/ui';

import { BOUND, UNIT } from '@/lib/build';
import { boundSide, writtenValue } from '@/lib/clinical';
import { magnitudeWriter } from '@/lib/magnitude';
import { useChartPeriod } from '@/lib/use-chart-period';
import { useRecorded } from '@/lib/use-recorded';

/**
 * The values of a query over time: straight lines with a mark at every value, opened on the period
 * that holds the latest ones. `data` is oldest first with an instant at `xKey`, and `recorded` has the
 * text each instant was recorded as. A point holds a value's bound and unit where the query asked for them
 * (`lib/result.ts`). `summary` speaks of all of `data`; what the period leaves out is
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
    const write = magnitudeWriter(useLocale());
    const bound = (point: ChartPoint, key: string) =>
        typeof point[key + BOUND] === 'string' ? String(point[key + BOUND]) : null;
    return (
        <ChartCard
            title={title}
            kind="line"
            data={period.points}
            xKey={xKey}
            series={series}
            summary={[summary, period.older].filter(Boolean).join(' ')}
            pointBound={({ series: key, point }) => boundSide(bound(point, key))}
            pointText={({ value, series: key, point }) =>
                `${writtenValue({ value: String(value), bound: bound(point, key) }, write)} ${point[key + UNIT] ?? ''}`.trim()
            }
            timeAxis={{
                tick: (at) => (period.overYears ? day : dayMonth)(recorded.get(at) ?? at),
                point: (at) => written(recorded.get(at) ?? at),
            }}
            {...period.choice}
        />
    );
}

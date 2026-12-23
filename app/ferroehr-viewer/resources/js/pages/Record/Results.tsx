// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    ChartCard,
    StatusBadge,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
    type ChartPoint,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { CutNote } from '@/components/CutNote';
import { FailureNote } from '@/components/FailureNote';
import { RecordedTime } from '@/components/RecordedTime';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { flagOf, writtenValue, type Flag } from '@/lib/clinical';
import { withPrintSymbols } from '@/lib/units';
import { compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { magnitudeWriter } from '@/lib/magnitude';
import { placeOf } from '@/lib/recorded';
import { useRecorded } from '@/lib/use-recorded';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow } from '@/types/view';

/** A laboratory result for one analyte (`views::record::Analyte`). */
type Analyte = {
    composition: string | null;
    test: string | null;
    name: string | null;
    value: string | null;
    units: string | null;
    status: string | null;
    low: string | null;
    high: string | null;
    guidance: string | null;
    time: string | null;
    laboratory: string | null;
    bound: string | null;
    over: string | null;
    text: string | null;
    precision: number | null;
    lowPrecision: number | null;
    highPrecision: number | null;
};

/** The page's props (`handlers::record::results`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    results: Part<Analyte[]>;
    cut: boolean;
    units: Record<string, string>;
    now: string;
};

/** The results of one analyte, newest first. */
type Series = { name: string; rows: Analyte[] };

/** The results grouped by analyte, in the order of each analyte's newest result. */
function seriesOf(results: readonly Analyte[], unnamed: string): Series[] {
    const byName = new Map<string, Analyte[]>();
    for (const row of results) {
        const name = row.name ?? unnamed;
        const rows = byName.get(name);
        if (rows) rows.push(row);
        else byName.set(name, [row]);
    }
    return [...byName].map(([name, rows]) => ({ name, rows }));
}

/** A flag as a badge, or nothing for a normal value. */
function FlagBadge({ flag }: Readonly<{ flag: Flag }>) {
    const t = useViewerMessages().results;
    if (flag === null) return null;
    return <StatusBadge tone="warn">{flag === 'high' ? t.high : t.low}</StatusBadge>;
}

/** The selected analyte: its heading, its results over time with the upper reference limit, and its table. */
function AnalyteResults({ ehrId, series }: Readonly<{ ehrId: string; series: Series }>) {
    const t = useViewerMessages().results;
    const { number } = useFormat();
    const { written, day, dayMonth } = useRecorded();
    const locale = useLocale();
    const write = magnitudeWriter(locale);
    const latest = series.rows[0];
    const units = latest?.units ?? '';
    const range =
        latest?.low != null && latest.high != null
            ? fill(t.range, {
                  low: writtenValue({ value: latest.low, precision: latest.lowPrecision }, write),
                  high: writtenValue({ value: latest.high, precision: latest.highPrecision }, write),
              })
            : (latest?.guidance ?? null);
    // The line joins measured points of one unit: "< 5" is no measured 5, 4 mmol/L is no 4 mg/L, and
    // "May 2026" is no moment.
    const timed = series.rows.filter(
        (row) =>
            row.time !== null &&
            placeOf(row.time) !== null &&
            row.value !== null &&
            row.over === null &&
            (row.bound === null || row.bound === '=') &&
            row.units === latest?.units &&
            Number.isFinite(Number(row.value)),
    );
    const drawn = timed
        .map((row) => ({ at: placeOf(row.time ?? '') ?? 0, time: row.time ?? '', value: Number(row.value) }))
        .sort((a, b) => a.at - b.at)
        .map(({ at, time, value }) => ({ when: new Date(at).toISOString(), time, value }));
    const data: ChartPoint[] = drawn.map(({ when, value }) => ({ when, value }));
    const recordedAt = new Map(drawn.map(({ when, time }) => [when, time]));
    const limit = (text: string | null | undefined) =>
        text != null && Number.isFinite(Number(text)) ? Number(text) : null;
    const low = limit(latest?.low);
    const high = limit(latest?.high);
    // Both limits are a band; one alone is a line at it.
    const normal =
        low !== null && high !== null
            ? { referenceRange: { from: low, to: high, label: t.normal } }
            : high !== null
              ? { reference: { value: high, label: t.upper } }
              : low !== null
                ? { reference: { value: low, label: t.lower } }
                : {};
    const undrawn = series.rows.length - timed.length;
    const oldest = drawn[0]?.time;
    const newest = drawn.at(-1)?.time;
    return (
        <section className="flex min-w-0 flex-col gap-4" aria-labelledby="analyte">
            <div className="flex flex-wrap items-start gap-3">
                <div className="mr-auto flex min-w-0 flex-col gap-1">
                    <h2 id="analyte" className="text-lg font-semibold">
                        {series.name}
                    </h2>
                    <p className="text-muted-foreground text-sm">
                        {[
                            units,
                            range ? fill(t.rangeLine, { range }) : '',
                            counted(locale, series.rows.length, t.count, number(series.rows.length)),
                        ]
                            .filter((part) => part !== '')
                            .join(' · ')}
                    </p>
                </div>
                {latest ? (
                    <p className="flex items-baseline gap-1.5">
                        <span className="text-3xl font-semibold tabular-nums">
                            {writtenValue(latest, write) || t.inComposition}
                        </span>
                        <span className="text-muted-foreground text-sm">{units}</span>
                    </p>
                ) : null}
            </div>
            {data.length > 1 && oldest && newest && latest ? (
                <ChartCard
                    title={t.chart}
                    data={data}
                    xKey="when"
                    series={[{ key: 'value', label: t.result }]}
                    timeAxis={{
                        tick: (at) => dayMonth(recordedAt.get(at) ?? at),
                        point: (at) => written(recordedAt.get(at) ?? at),
                    }}
                    {...normal}
                    summary={[
                        fill(t.summary, {
                            count: number(data.length),
                            name: series.name,
                            first: day(oldest),
                            last: day(newest),
                            value: writtenValue(latest, write) || t.inComposition,
                            units,
                        }),
                        undrawn > 0 ? counted(locale, undrawn, t.undrawn, number(undrawn)) : '',
                    ]
                        .filter(Boolean)
                        .join(' ')}
                />
            ) : null}
            <Table>
                <TableCaption className="sr-only">{fill(t.caption, { name: series.name })}</TableCaption>
                <TableHeader>
                    <TableRow>
                        <TableHead>{t.collected}</TableHead>
                        <TableHead className="text-right">{t.value}</TableHead>
                        <TableHead>{t.flag}</TableHead>
                        <TableHead phone="hide">{t.laboratory}</TableHead>
                    </TableRow>
                </TableHeader>
                <TableBody>
                    {series.rows.map((row, index) => (
                        <TableRow key={`${row.composition ?? ''}${row.time ?? ''}${index}`}>
                            <TableCell oneLine className="text-muted-foreground">
                                {row.time === null ? (
                                    ''
                                ) : row.composition ? (
                                    <Link href={compositionHref(ehrId, row.composition)} className="hover:underline">
                                        <RecordedTime at={row.time} />
                                    </Link>
                                ) : (
                                    <RecordedTime at={row.time} />
                                )}
                            </TableCell>
                            <TableCell className="text-right font-medium tabular-nums">
                                {writtenValue(row, write)
                                    ? `${writtenValue(row, write)} ${row.units ?? ''}`.trim()
                                    : t.inComposition}
                            </TableCell>
                            <TableCell oneLine>
                                <FlagBadge flag={flagOf(row)} />
                            </TableCell>
                            <TableCell phone="hide">{row.laboratory ?? ''}</TableCell>
                        </TableRow>
                    ))}
                </TableBody>
            </Table>
        </section>
    );
}

/**
 * Every laboratory result of a record by analyte: the analytes with their latest value and flag, and
 * for the one picked its results over time against its reference range and as a table. Each
 * result opens the composition that holds it.
 */
export default function RecordResults({ ehrId, record, cut, results, units, now }: Readonly<Props>) {
    const t = useViewerMessages().results;
    const { day } = useRecorded();
    const write = magnitudeWriter(useLocale());
    const all = results.state === 'read' ? seriesOf(withPrintSymbols(results.value, units), t.unnamed) : [];
    const [picked, setPicked] = useState<string | null>(null);
    const shown = all.find((series) => series.name === picked) ?? all[0];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="results" now={now} />
                {results.state === 'failed' ? (
                    <FailureNote failure={results.failure} />
                ) : all.length === 0 || !shown ? (
                    <p className="text-muted-foreground text-sm">{t.none}</p>
                ) : (
                    <div className="flex flex-col gap-4">
                        <CutNote cut={cut} count={results.value.length} />
                        <div className="flex flex-wrap items-start gap-4">
                            <nav aria-label={t.analytes} className="flex min-w-0 flex-[1_1_200px] flex-col gap-0.5">
                                {all.map((series) => {
                                    const latest = series.rows[0];
                                    const written = latest ? writtenValue(latest, write) || t.inComposition : '';
                                    return (
                                        <button
                                            key={series.name}
                                            type="button"
                                            aria-current={series === shown ? 'true' : undefined}
                                            onClick={() => setPicked(series.name)}
                                            className={`hover:bg-muted flex items-center gap-2 rounded-md px-3 py-2.5 text-left ${series === shown ? 'bg-muted' : ''}`}
                                        >
                                            <span className="mr-auto flex min-w-0 flex-col gap-0.5">
                                                <span className="font-medium">{series.name}</span>
                                                <span className="text-muted-foreground text-xs">
                                                    {latest?.time
                                                        ? fill(t.latest, {
                                                              value: written,
                                                              units: latest.units ?? '',
                                                              when: day(latest.time),
                                                          })
                                                        : written}
                                                </span>
                                            </span>
                                            {latest ? <FlagBadge flag={flagOf(latest)} /> : null}
                                        </button>
                                    );
                                })}
                            </nav>
                            <div className="min-w-0 flex-[4_1_560px]">
                                <AnalyteResults ehrId={ehrId} series={shown} />
                            </div>
                        </div>
                        <p className="text-muted-foreground text-sm">{t.source}</p>
                    </div>
                )}
            </div>
        </>
    );
}

RecordResults.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'results' },
    ],
});

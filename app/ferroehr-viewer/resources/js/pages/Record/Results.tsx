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

import { AboutNote } from '@/components/AboutNote';
import { CutNote } from '@/components/CutNote';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RecordedTime } from '@/components/RecordedTime';
import { useViewerMessages } from '@/lang';
import { boundSide, flagOf, writtenAccuracy, writtenValue, type Flag } from '@/lib/clinical';
import { durationWriter } from '@/lib/duration';
import { summarisedText } from '@/lib/rm';
import { withPrintSymbols } from '@/lib/units';
import { compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { magnitudeWriter, type WriteMagnitude } from '@/lib/magnitude';
import { placeOf } from '@/lib/recorded';
import { useRecorded } from '@/lib/use-recorded';
import { useChartPeriod } from '@/lib/use-chart-period';
import type { FrameProps } from '@/types/global';
import type { About, Part, PatientRow, Summarised } from '@/types/view';

/** A laboratory result for one analyte (`views::record::Analyte`). */
type Analyte = {
    about: About | null;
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
    lowExcluded: boolean;
    highExcluded: boolean;
    accuracy: { half: string; percent: boolean } | null;
    /** What an interval such as a mean over a day says of the value, null for the value itself. */
    summarised: Summarised | null;
    absent: boolean;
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
type Series = { key: string; name: string; about: About | null; rows: Analyte[] };

/**
 * The results grouped by analyte, in the order of each analyte's newest result; those of another
 * person than the patient stand apart.
 */
function seriesOf(results: readonly Analyte[], unnamed: string): Series[] {
    const byKey = new Map<string, Series>();
    for (const row of results) {
        const name = row.name ?? unnamed;
        const key = JSON.stringify([name, row.about?.relationship, row.about?.name, row.about !== null]);
        const series = byKey.get(key);
        if (series) series.rows.push(row);
        else byKey.set(key, { key, name, about: row.about, rows: [row] });
    }
    return [...byKey.values()];
}

/** A flag as a badge, or nothing for a normal value. */
function FlagBadge({ flag }: Readonly<{ flag: Flag }>) {
    const t = useViewerMessages().results;
    if (flag === null) return null;
    return <StatusBadge tone="warn">{flag === 'high' ? t.high : t.low}</StatusBadge>;
}

/** The normal range `row` carries, each end it has with its comparison where it stands alone or is left out. */
function rangeText(row: Analyte, write: WriteMagnitude, t: { range: string }): string | null {
    const low = writtenValue({ value: row.low, precision: row.lowPrecision }, write);
    const high = writtenValue({ value: row.high, precision: row.highPrecision }, write);
    if (low && high && !row.lowExcluded && !row.highExcluded) return fill(t.range, { low, high });
    const ends = [low && `${row.lowExcluded ? '>' : '≥'} ${low}`, high && `${row.highExcluded ? '<' : '≤'} ${high}`];
    return ends.filter(Boolean).join(', ') || null;
}

/** A result as the page writes it: its value and accuracy, its text, or why there is none. */
function resultText(row: Analyte, write: WriteMagnitude, t: { inComposition: string; absent: string }): string {
    if (row.absent) return fill(t.absent, { why: row.text ?? '' });
    return writtenValue(row, write) || t.inComposition;
}

/** A result with its units and accuracy, as the table and the chart write it: "4.0 mmol/L". */
function valueLine(row: Analyte, write: WriteMagnitude, t: { inComposition: string; absent: string }): string {
    return `${resultText(row, write, t)} ${row.units ?? ''}`.trim() + writtenAccuracy(row, write);
}

/** The selected analyte: its heading, its results over time with their reference range, and its table. */
function AnalyteResults({ ehrId, series }: Readonly<{ ehrId: string; series: Series }>) {
    const t = useViewerMessages().results;
    const { number } = useFormat();
    const { written, day, dayMonth } = useRecorded();
    const locale = useLocale();
    const write = magnitudeWriter(locale);
    const { entry } = useViewerMessages().values;
    const summed = (summarised: Summarised) => summarisedText(summarised, entry, durationWriter(locale));
    const latest = series.rows[0];
    const units = latest?.units ?? '';
    const range = latest ? (rangeText(latest, write, t) ?? latest.guidance) : null;
    // The line joins points of one unit: 4 mmol/L is no 4 mg/L, and "May 2026" is no moment. A bound such as
    // "< 5" is drawn as one, with a mark of its own.
    const timed = series.rows.filter(
        (row) =>
            row.time !== null &&
            placeOf(row.time) !== null &&
            row.value !== null &&
            row.over === null &&
            row.summarised === null &&
            row.units === latest?.units &&
            Number.isFinite(Number(row.value)),
    );
    const drawn = timed
        .map((row) => ({ at: placeOf(row.time ?? '') ?? 0, time: row.time ?? '', row }))
        .sort((a, b) => a.at - b.at)
        .map(({ at, time, row }) => ({ when: new Date(at).toISOString(), time, row }));
    const data: ChartPoint[] = drawn.map(({ when, row }) => ({
        when,
        value: Number(row.value),
        written: valueLine(row, write, t),
        bound: row.bound ?? '=',
    }));
    const recordedAt = new Map(drawn.map(({ when, time }) => [when, time]));
    const period = useChartPeriod(data, 'when');
    const undrawn = series.rows.length - timed.length;
    const limit = (text: string | null | undefined) =>
        text != null && Number.isFinite(Number(text)) ? Number(text) : null;
    const low = limit(latest?.low);
    const high = limit(latest?.high);
    // A limit is written with the precision it was stated in, and a tick of the axis with its own digits.
    const limitText = (value: number) =>
        write(
            value,
            value === high ? (latest?.highPrecision ?? null) : value === low ? (latest?.lowPrecision ?? null) : null,
        );
    // Both limits are a band; one alone is a line at it.
    const normal =
        low !== null && high !== null
            ? { referenceRange: { from: low, to: high, label: t.normal } }
            : high !== null
              ? { reference: { value: high, label: `${t.upper} ${limitText(high)}` } }
              : low !== null
                ? { reference: { value: low, label: `${t.lower} ${limitText(low)}` } }
                : {};
    const recorded = (point: ChartPoint | undefined) => recordedAt.get(String(point?.when));
    const oldest = recorded(period.points[0]);
    const newest = recorded(period.points.at(-1));
    return (
        <section className="flex min-w-0 flex-col gap-4" aria-labelledby="analyte">
            <div className="flex flex-wrap items-start gap-3">
                <div className="mr-auto flex min-w-0 flex-col gap-1">
                    <h2 id="analyte" className="text-lg font-semibold">
                        {series.name}
                    </h2>
                    <AboutNote about={series.about} />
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
                        <span className="text-3xl font-semibold tabular-nums">{resultText(latest, write, t)}</span>
                        <span className="text-muted-foreground text-sm">{units}</span>
                        {latest.summarised === null ? null : (
                            <span className="text-muted-foreground text-sm">{summed(latest.summarised)}</span>
                        )}
                    </p>
                ) : null}
            </div>
            {data.length > 1 && oldest && newest && latest ? (
                <ChartCard
                    title={t.chart}
                    kind="line"
                    data={period.points}
                    xKey="when"
                    series={[{ key: 'value', label: t.result }]}
                    pointText={({ point }) => String(point.written)}
                    pointBound={({ point }) => boundSide(String(point.bound))}
                    valueText={limitText}
                    timeAxis={{
                        tick: (at) => (period.overYears ? day : dayMonth)(recordedAt.get(at) ?? at),
                        point: (at) => written(recordedAt.get(at) ?? at),
                    }}
                    {...normal}
                    {...period.choice}
                    summary={[
                        fill(t.summary, {
                            count: number(period.points.length),
                            name: series.name,
                            first: day(oldest),
                            last: day(newest),
                            value: resultText(latest, write, t),
                            units,
                        }),
                        period.older,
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
                                {valueLine(row, write, t)}
                                {row.summarised === null ? null : (
                                    <span className="text-muted-foreground block text-xs font-normal">
                                        {summed(row.summarised)}
                                    </span>
                                )}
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
    const shown = all.find((series) => series.key === picked) ?? all[0];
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
                                    const written = latest ? resultText(latest, write, t) : '';
                                    return (
                                        <button
                                            key={series.key}
                                            type="button"
                                            aria-current={series === shown ? 'true' : undefined}
                                            onClick={() => setPicked(series.key)}
                                            className={`hover:bg-muted flex items-center gap-2 rounded-md px-3 py-2.5 text-left ${series === shown ? 'bg-muted' : ''}`}
                                        >
                                            <span className="mr-auto flex min-w-0 flex-col gap-0.5">
                                                <span className="font-medium">{series.name}</span>
                                                <AboutNote about={series.about} />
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
                                <AnalyteResults key={shown.key} ehrId={ehrId} series={shown} />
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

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
import { useViewerMessages } from '@/lang';
import { flagOf, writtenAccuracy, writtenValue, type Flag } from '@/lib/clinical';
import { durationWriter } from '@/lib/duration';
import { summarisedText } from '@/lib/rm';
import { withPrintSymbols } from '@/lib/units';
import { compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { magnitudeWriter, type WriteMagnitude } from '@/lib/magnitude';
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

/** The selected analyte: its heading, its results over time with the upper reference limit, and its table. */
function AnalyteResults({ ehrId, series, now }: Readonly<{ ehrId: string; series: Series; now: string }>) {
    const t = useViewerMessages().results;
    const { number, moment, recent, date, dayMonth } = useFormat();
    const locale = useLocale();
    const write = magnitudeWriter(locale);
    const { entry } = useViewerMessages().values;
    const summed = (summarised: Summarised) => summarisedText(summarised, entry, durationWriter(locale));
    const latest = series.rows[0];
    const units = latest?.units ?? '';
    const range = latest ? (rangeText(latest, write, t) ?? latest.guidance) : null;
    // The line joins measured points of one unit: "< 5" is no measured 5 and 4 mmol/L is no 4 mg/L.
    const timed = series.rows.filter(
        (row) =>
            row.time !== null &&
            row.value !== null &&
            row.over === null &&
            row.summarised === null &&
            (row.bound === null || row.bound === '=') &&
            row.units === latest?.units &&
            Number.isFinite(Number(row.value)),
    );
    const data: ChartPoint[] = timed
        .slice()
        .reverse()
        .map((row) => ({ when: row.time ?? '', value: Number(row.value) }));
    const undrawn = series.rows.length - timed.length;
    const high = latest?.high != null ? Number(latest.high) : null;
    const oldest = timed.at(-1)?.time;
    const newest = timed[0]?.time;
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
                    data={data}
                    xKey="when"
                    series={[{ key: 'value', label: t.result }]}
                    formatX={(value) => dayMonth(String(value))}
                    reference={high !== null && Number.isFinite(high) ? { value: high, label: t.upper } : undefined}
                    summary={[
                        fill(t.summary, {
                            count: number(data.length),
                            name: series.name,
                            first: date(oldest),
                            last: date(newest),
                            value: resultText(latest, write, t),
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
                                        {recent(row.time, now)}
                                    </Link>
                                ) : (
                                    moment(row.time)
                                )}
                            </TableCell>
                            <TableCell className="text-right font-medium tabular-nums">
                                {`${resultText(row, write, t)} ${row.units ?? ''}`.trim() + writtenAccuracy(row, write)}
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
 * for the one picked its results over time against the upper reference limit and as a table. Each
 * result opens the composition that holds it.
 */
export default function RecordResults({ ehrId, record, cut, results, units, now }: Readonly<Props>) {
    const t = useViewerMessages().results;
    const { date } = useFormat();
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
                                                              when: date(latest.time),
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
                                <AnalyteResults ehrId={ehrId} series={shown} now={now} />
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

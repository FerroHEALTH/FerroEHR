// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Button,
    Card,
    CardContent,
    ChartCard,
    SegmentedChoice,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import { useState, type ReactNode } from 'react';

import { ExportResult } from '@/components/ExportResult';
import { FailureNote } from '@/components/FailureNote';
import { RecordedTime } from '@/components/RecordedTime';
import { useViewerMessages } from '@/lang';
import type { Exported } from '@/lib/export';
import { counted, fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import { magnitudeWriter } from '@/lib/magnitude';
import { TIME } from '@/lib/build';
import { chartOf } from '@/lib/result';
import { around, valueColumns, type ValueColumn } from '@/lib/valued';
import type { NamedPatient, Part, StoredRan } from '@/types/view';

/** A cell of a result row: a patient by name, text as written, a number in the locale, else JSON. */
function Cell({ value, patients }: Readonly<{ value: unknown; patients: readonly NamedPatient[] }>) {
    const { day } = useRecorded();
    const locale = useLocale();
    const { query: t, nameUnknown } = useViewerMessages();
    if (value === null || value === undefined)
        return <span className="text-muted-foreground text-xs italic">{t.noValue}</span>;
    if (typeof value === 'number') return <span className="tabular-nums">{magnitudeWriter(locale)(value, null)}</span>;
    if (typeof value === 'string') {
        const patient = patients.find((candidate) => candidate.ehrId === value);
        if (!patient) return <>{value}</>;
        return (
            <span className="flex flex-col">
                <span className="font-medium">
                    {patient.name ?? (patient.nameUnknown ? nameUnknown[patient.nameUnknown].short : t.noCard)}
                </span>
                <span className="text-muted-foreground text-xs">
                    {[patient.birthDate ? day(patient.birthDate) : null, patient.sex].filter(Boolean).join(' · ')}
                </span>
                <code className="text-muted-foreground font-mono text-xs" title={value}>
                    {value.slice(0, 8)}…
                </code>
            </span>
        );
    }
    if (typeof value === 'boolean') return <>{String(value)}</>;
    return <code className="font-mono text-xs break-all">{JSON.stringify(value)}</code>;
}

/**
 * The rows a run answered: a heading with how many and which page, the request it sent, a table of
 * the rows or a chart of them over time where a column holds instants and others numbers, and the
 * buttons to the page before and after. A result that names a patient by EHR id shows the name,
 * birth date and sex. `notRun` stands in before the first run.
 */
export function QueryResult({
    run,
    patients,
    notRun,
    built = false,
    changed = false,
    busy,
    exported,
    onPage,
}: Readonly<{
    run: Part<StoredRan> | null;
    patients?: Part<NamedPatient[]> | null;
    notRun: string;
    /** Whether the query builder wrote the query, whose columns say what a value means. */
    built?: boolean;
    /** Whether the form asks for something else than what ran by now. */
    changed?: boolean;
    busy: boolean;
    /** What the rows on screen are of, for the export of all of them. */
    exported: Exported | null;
    /** Draws another page of what ran; none while the page does not hold what that was. */
    onPage: ((page: number) => void) | null;
}>) {
    const t = useViewerMessages().query;
    const locale = useLocale();
    const { number } = useFormat();
    const { dayMonth, written } = useRecorded();
    const [view, setView] = useState('table');
    const ran = run?.state === 'read' ? run.value : null;
    const named = patients?.state === 'read' ? patients.value : [];
    const chart = ran ? chartOf(ran) : null;
    const names = ran?.columns ?? [];
    const columns: ValueColumn[] = built ? valueColumns(names) : names.map((name, at) => ({ name, at }));
    let body: ReactNode;
    if (run === null) body = <p className="text-muted-foreground text-sm">{notRun}</p>;
    else if (run.state === 'failed') body = <FailureNote failure={run.failure} />;
    else if (run.value.rows.length === 0) body = <p className="text-muted-foreground text-sm">{t.noRows}</p>;
    else if (chart && view === 'chart')
        body = (
            <ChartCard
                title={t.results}
                data={chart.points}
                xKey={chart.x}
                series={chart.series.map((key) => ({ key, label: key }))}
                summary={[
                    fill(t.chartSummary, { rows: number(chart.points.length), x: chart.x }),
                    chart.bounded > 0 ? counted(locale, chart.bounded, t.chartBounded, number(chart.bounded)) : '',
                    chart.unplaced > 0 ? counted(locale, chart.unplaced, t.chartUnplaced, number(chart.unplaced)) : '',
                ]
                    .filter(Boolean)
                    .join(' ')}
                timeAxis={{
                    tick: (at) => dayMonth(chart.recorded.get(at) ?? at),
                    point: (at) => written(chart.recorded.get(at) ?? at),
                }}
            />
        );
    else
        body = (
            <Card>
                <CardContent>
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead className="w-10">#</TableHead>
                                {columns.map(({ name: column, at }) => (
                                    <TableHead key={at}>{column}</TableHead>
                                ))}
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {run.value.rows.map((row, index) => (
                                <TableRow key={`${String(run.value.page)}:${String(index)}`}>
                                    <TableCell oneLine className="text-muted-foreground tabular-nums">
                                        {number(run.value.page * run.value.size + index + 1)}
                                    </TableCell>
                                    {columns.map((column) => {
                                        const value = row[column.at];
                                        const { before, after } = around(column, row);
                                        const cell =
                                            built && column.name === TIME && typeof value === 'string' ? (
                                                <RecordedTime at={value} />
                                            ) : (
                                                <Cell value={value} patients={named} />
                                            );
                                        return (
                                            <TableCell key={column.at}>
                                                {value === null || value === undefined || !(before || after) ? (
                                                    cell
                                                ) : (
                                                    <>
                                                        {before} {cell} {after}
                                                    </>
                                                )}
                                            </TableCell>
                                        );
                                    })}
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            </Card>
        );
    return (
        <section aria-labelledby="results" className="flex flex-col gap-3">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                <h2 id="results" className="text-lg font-semibold">
                    {t.results}
                </h2>
                {ran ? (
                    <span className="text-muted-foreground text-sm">
                        {[
                            fill(t.ranMeta, {
                                rows: counted(locale, ran.rows.length, t.rows, number(ran.rows.length)),
                                page: number(ran.page + 1),
                            }),
                            ran.windowed ? t.ownWindow : '',
                        ]
                            .filter(Boolean)
                            .join(' · ')}
                    </span>
                ) : null}
                {chart ? (
                    <div className="sm:ml-auto">
                        <SegmentedChoice
                            label={t.view}
                            name="result-view"
                            choices={[
                                { value: 'table', label: t.table },
                                { value: 'chart', label: t.chart },
                            ]}
                            value={view}
                            onChange={setView}
                        />
                    </div>
                ) : null}
            </div>
            {ran ? <code className="text-muted-foreground font-mono text-xs">{ran.request}</code> : null}
            {ran && ran.rows.length > 0 && exported ? <ExportResult exported={exported} /> : null}
            {patients?.state === 'failed' ? <FailureNote failure={patients.failure} /> : null}
            {ran && changed ? (
                <Alert role="status">
                    <AlertDescription>{t.changed}</AlertDescription>
                </Alert>
            ) : null}
            {body}
            {ran && ran.unordered && (ran.page > 0 || ran.more) ? (
                <p className="text-muted-foreground text-sm">{t.unordered}</p>
            ) : null}
            {ran && onPage && (ran.page > 0 || ran.more) ? (
                <div className="flex justify-end gap-2">
                    <Button
                        variant="outline"
                        size="icon"
                        aria-label={t.previous}
                        disabled={ran.page === 0 || busy}
                        onClick={() => onPage(ran.page - 1)}
                    >
                        <ChevronLeftIcon aria-hidden="true" />
                    </Button>
                    <Button
                        variant="outline"
                        size="icon"
                        aria-label={t.next}
                        disabled={!ran.more || busy}
                        onClick={() => onPage(ran.page + 1)}
                    >
                        <ChevronRightIcon aria-hidden="true" />
                    </Button>
                </div>
            ) : null}
        </section>
    );
}

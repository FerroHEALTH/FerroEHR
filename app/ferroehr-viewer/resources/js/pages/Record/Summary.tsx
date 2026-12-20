// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardAction,
    CardContent,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    buttonVariants,
    dateWriter,
    useFormat,
    useLocale,
    utcDay,
} from '@ferrohealth/ui';
import { Head, Link, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { compositionHref, recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow } from '@/types/view';

/** A composition of the recent list (`views::record::Recent`). */
type Recent = { composition: string | null; name: string | null; composer: string | null; start: string | null };

/** An entry of a summary list (`views::record::Item`). */
type Item = { composition: string | null; title: string | null; details: string[] };

/** The summary's lists (`views::record::Summary`). */
type Summary = {
    recent: Part<Recent[]>;
    problems: Part<Item[]>;
    medication: Part<Item[]>;
    allergies: Part<Item[]>;
};

/**
 * The onset of a problem as the summary writes it: a whole day, a month or a year (the partial
 * dates a `DV_DATE_TIME` admits) after "Since", and any other text as it is.
 */
function useOnset(): (value: string) => string {
    const t = useViewerMessages().summary;
    const locale = useLocale();
    const { preferences } = usePage().props;
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    return (value) => {
        const whole = /^(\d{4}-\d{2}-\d{2})/.exec(value);
        if (whole?.[1]) return fill(t.since, { date: day.date(utcDay(whole[1])) });
        const month = /^(\d{4})-(\d{2})$/.exec(value);
        if (month?.[1] && month[2]) {
            const at = new Date(Date.UTC(Number(month[1]), Number(month[2]) - 1, 1));
            const written = new Intl.DateTimeFormat(locale, { month: 'short', year: 'numeric', timeZone: 'UTC' });
            return fill(t.since, { date: written.format(at) });
        }
        if (/^\d{4}$/.test(value)) return fill(t.since, { date: value });
        return value;
    };
}

/** One list of the summary's rail as a card: its heading and its entries, or how its read failed. */
function Rail({
    title,
    part,
    none,
    lead,
}: Readonly<{ title: string; part: Part<Item[]>; none: string; lead?: (detail: string) => string }>) {
    const t = useViewerMessages().summary;
    let body: ReactNode;
    if (part.state === 'failed') body = <FailureNote failure={part.failure} />;
    else if (part.value.length === 0) body = <p className="text-muted-foreground text-sm">{none}</p>;
    else
        body = (
            <ul className="flex flex-col gap-3">
                {part.value.map((item, index) => {
                    const [first, ...rest] = item.details;
                    const details = first !== undefined && lead ? [lead(first), ...rest] : item.details;
                    return (
                        <li key={item.composition ?? index} className="flex flex-col">
                            <span className="text-sm font-medium">{item.title ?? t.unnamed}</span>
                            {details.length > 0 ? (
                                <span className="text-muted-foreground text-sm">{details.join(' · ')}</span>
                            ) : null}
                        </li>
                    );
                })}
            </ul>
        );
    return (
        <Card>
            <CardHeader>
                <CardTitle>
                    <h2>{title}</h2>
                </CardTitle>
            </CardHeader>
            <CardContent>{body}</CardContent>
        </Card>
    );
}

/**
 * A record's summary: its latest compositions beside the problems, the medication and the
 * allergies the record holds, each read by AQL over the archetype it names.
 */
export default function RecordSummary({
    ehrId,
    record,
    summary,
    now,
}: Readonly<{ ehrId: string; record: Part<PatientRow>; summary: Summary; now: string }>) {
    const t = useViewerMessages().summary;
    const { number, recent: written } = useFormat();
    const onset = useOnset();
    const title = record.state === 'read' ? (record.value.name ?? t.unnamedRecord) : t.unnamedRecord;
    const { recent } = summary;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="summary" now={now} />
                <div className="grid gap-6 lg:grid-cols-3">
                    <Card className="min-w-0 self-start lg:col-span-2">
                        <CardHeader>
                            <CardTitle>
                                <h2>{t.recent}</h2>
                            </CardTitle>
                            {record.state === 'read' ? (
                                <CardAction>
                                    <Link
                                        href={recordHref(ehrId, 'compositions')}
                                        className={buttonVariants({ variant: 'ghost', size: 'sm' })}
                                        aria-label={fill(t.allLabel, { count: number(record.value.compositions) })}
                                    >
                                        {fill(t.all, { count: number(record.value.compositions) })}
                                    </Link>
                                </CardAction>
                            ) : null}
                        </CardHeader>
                        <CardContent>
                            {recent.state === 'failed' ? (
                                <FailureNote failure={recent.failure} />
                            ) : recent.value.length === 0 ? (
                                <p className="text-muted-foreground text-sm">{t.noCompositions}</p>
                            ) : (
                                <Table>
                                    <TableCaption className="sr-only">{t.recent}</TableCaption>
                                    <TableHeader>
                                        <TableRow>
                                            <TableHead>{t.composition}</TableHead>
                                            <TableHead className="hidden sm:table-cell">{t.composer}</TableHead>
                                            <TableHead className="text-right sm:text-left">{t.time}</TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {recent.value.map((row, index) => (
                                            <TableRow key={row.composition ?? index}>
                                                <TableCell className="font-medium whitespace-normal">
                                                    {row.composition ? (
                                                        <Link
                                                            href={compositionHref(ehrId, row.composition)}
                                                            className="hover:underline"
                                                        >
                                                            {row.name ?? t.unnamed}
                                                        </Link>
                                                    ) : (
                                                        (row.name ?? t.unnamed)
                                                    )}
                                                </TableCell>
                                                <TableCell className="hidden sm:table-cell">
                                                    {row.composer ?? ''}
                                                </TableCell>
                                                <TableCell className="text-muted-foreground text-right whitespace-nowrap sm:text-left">
                                                    {row.start ? written(row.start, now) : ''}
                                                </TableCell>
                                            </TableRow>
                                        ))}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                    <aside className="flex min-w-0 flex-col gap-6">
                        <Rail title={t.problems} part={summary.problems} none={t.noProblems} lead={onset} />
                        <Rail title={t.medication} part={summary.medication} none={t.noMedication} />
                        <Rail title={t.allergies} part={summary.allergies} none={t.noAllergies} />
                    </aside>
                </div>
            </div>
        </>
    );
}

RecordSummary.layout = (props: { record: Part<PatientRow> }): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name }
            : { nav: 'record' },
    ],
});

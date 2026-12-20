// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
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

/** One list of the summary's rail: its heading, its line and its entries, or how its read failed. */
function Rail({
    title,
    line,
    part,
    none,
}: Readonly<{ title: string; line: string; part: Part<Item[]>; none: string }>) {
    const t = useViewerMessages().summary;
    let body: ReactNode;
    if (part.state === 'failed') body = <FailureNote failure={part.failure} />;
    else if (part.value.length === 0) body = <p className="text-muted-foreground text-sm">{none}</p>;
    else
        body = (
            <ul className="flex flex-col gap-3">
                {part.value.map((item, index) => (
                    <li key={item.composition ?? index} className="flex flex-col">
                        <span className="text-sm font-medium">{item.title ?? t.unnamed}</span>
                        {item.details.length > 0 ? (
                            <span className="text-muted-foreground text-sm">{item.details.join(' · ')}</span>
                        ) : null}
                    </li>
                ))}
            </ul>
        );
    return (
        <section aria-labelledby={`rail-${title}`} className="flex flex-col gap-3">
            <div className="flex flex-col">
                <h2 id={`rail-${title}`} className="text-base font-semibold">
                    {title}
                </h2>
                <span className="text-muted-foreground text-xs">{line}</span>
            </div>
            {body}
        </section>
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
}: Readonly<{ ehrId: string; record: Part<PatientRow>; summary: Summary }>) {
    const t = useViewerMessages().summary;
    const { moment, number } = useFormat();
    const title = record.state === 'read' ? (record.value.name ?? t.unnamedRecord) : t.unnamedRecord;
    const { recent } = summary;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="summary" />
                <div className="grid gap-6 lg:grid-cols-3">
                    <Card className="min-w-0 lg:col-span-2">
                        <CardHeader>
                            <CardTitle>
                                <h2>{t.recent}</h2>
                            </CardTitle>
                            {record.state === 'read' ? (
                                <CardDescription>
                                    {fill(t.all, { count: number(record.value.compositions) })}
                                </CardDescription>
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
                                            <TableHead>{t.composer}</TableHead>
                                            <TableHead>{t.time}</TableHead>
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {recent.value.map((row, index) => (
                                            <TableRow key={row.composition ?? index}>
                                                <TableCell className="font-medium">{row.name ?? t.unnamed}</TableCell>
                                                <TableCell>{row.composer ?? ''}</TableCell>
                                                <TableCell className="text-muted-foreground">
                                                    {row.start ? moment(row.start) : ''}
                                                </TableCell>
                                            </TableRow>
                                        ))}
                                    </TableBody>
                                </Table>
                            )}
                        </CardContent>
                    </Card>
                    <aside className="flex flex-col gap-6">
                        <Rail title={t.problems} line={t.problemsLine} part={summary.problems} none={t.noProblems} />
                        <Rail
                            title={t.medication}
                            line={t.medicationLine}
                            part={summary.medication}
                            none={t.noMedication}
                        />
                        <Rail
                            title={t.allergies}
                            line={t.allergiesLine}
                            part={summary.allergies}
                            none={t.noAllergies}
                        />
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

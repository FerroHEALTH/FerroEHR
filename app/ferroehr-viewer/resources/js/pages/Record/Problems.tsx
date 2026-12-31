// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    StatusBadge,
    Tabs,
    TabsList,
    TabsTrigger,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { AboutNote } from '@/components/AboutNote';
import { CutNote } from '@/components/CutNote';
import { DraftNote } from '@/components/DraftNote';
import { EmptyList } from '@/components/ArchivedNote';
import { FailureNote } from '@/components/FailureNote';
import { FiledUnder } from '@/components/FiledUnder';
import { ListLacks } from '@/components/LeftOutNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { problemsIn, useEnded, type ProblemList } from '@/lib/clinical';
import { useRecorded } from '@/lib/use-recorded';
import { archivedSince, compositionHref, recordHref } from '@/lib/ehr';
import { useWriter } from '@/lib/writer';
import type { FrameProps } from '@/types/global';
import type { Lacking, Part, PatientRow, Problem } from '@/types/view';

/** The problems a tab shows. */
type Shown = ProblemList | 'all';

/** The page's props (`handlers::record::problems`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    problems: Part<Problem[]>;
    leftOut: Part<Lacking>;
    cut: boolean;
    now: string;
};

/**
 * Every problem and diagnosis of a record, newest first, with its code, onset, severity, the
 * composer who recorded it, the heading it was filed under and where the record says it stands. What is
 * past without an end has a list of its own. Each row opens the composition that holds it.
 */
export default function RecordProblems({ ehrId, record, leftOut, cut, problems, now }: Readonly<Props>) {
    const t = useViewerMessages().problems;
    const { writer } = useWriter();
    const { number } = useFormat();
    const { day } = useRecorded();
    const ended = useEnded();
    const [shown, setShown] = useState<Shown>('open');
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const all = problems.state === 'read' ? problems.value : [];
    const lists = {
        open: problemsIn(all, 'open'),
        history: problemsIn(all, 'history'),
        ended: problemsIn(all, 'ended'),
        all,
    };
    const rows = lists[shown];
    const tabs = (['open', 'history', 'ended', 'all'] as const).filter(
        (list) => list !== 'history' || lists.history.length > 0,
    );
    const columns: DataTableColumn<Problem>[] = [
        {
            id: 'name',
            header: t.problem,
            cell: ({ row }) => (
                <span className="flex flex-col items-start gap-1">
                    {row.original.composition ? (
                        <Link
                            href={compositionHref(ehrId, row.original.composition)}
                            className="font-medium hover:underline"
                        >
                            {row.original.name ?? t.unnamed}
                        </Link>
                    ) : (
                        <span className="font-medium">{row.original.name ?? t.unnamed}</span>
                    )}
                    <DraftNote draft={row.original.draft} />
                    <AboutNote about={row.original.about} />
                    <FiledUnder sections={row.original.sections} />
                </span>
            ),
        },
        {
            id: 'code',
            header: t.code,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) =>
                row.original.code ? (
                    <span className="text-muted-foreground font-mono text-xs">
                        {[row.original.terminology, row.original.code].filter(Boolean).join(' ')}
                    </span>
                ) : null,
        },
        {
            id: 'onset',
            header: t.onset,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => (row.original.onset ? day(row.original.onset) : ''),
        },
        {
            id: 'severity',
            header: t.severity,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => row.original.severity ?? '',
        },
        {
            id: 'recorder',
            header: t.recorder,
            meta: { phone: 'hide' },
            cell: ({ row }) => writer(row.original.recorder),
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => {
                const { standing } = row.original;
                const end = ended(row.original);
                return (
                    <span className="flex flex-col items-start gap-0.5">
                        <StatusBadge tone={standing === 'active' || standing === 'relapsed' ? 'info' : 'neutral'}>
                            {t.standings[standing]}
                        </StatusBadge>
                        {end === null ? null : <span className="text-muted-foreground text-xs">{end}</span>}
                    </span>
                );
            },
        },
    ];
    const pick = (value: unknown) => {
        const picked = tabs.find((list) => list === value);
        if (picked) {
            setShown(picked);
            setPage({ index: 0, size: page.size });
        }
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="problems" now={now} />
                <ListLacks ehrId={ehrId} leftOut={leftOut} />
                {problems.state === 'failed' ? (
                    <FailureNote failure={problems.failure} />
                ) : (
                    <div className="flex flex-col gap-4">
                        <CutNote cut={cut} count={problems.value.length} />
                        <Tabs value={shown} onValueChange={pick}>
                            <TabsList aria-label={t.shown}>
                                {tabs.map((list) => (
                                    <TabsTrigger key={list} value={list}>
                                        {archivedSince(record) === null
                                            ? `${t.lists[list]} ${number(lists[list].length)}`
                                            : t.lists[list]}
                                    </TabsTrigger>
                                ))}
                            </TabsList>
                        </Tabs>
                        {shown === 'all' ? null : <p className="text-muted-foreground text-sm">{t.lines[shown]}</p>}
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => String(all.indexOf(row))}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            optionalColumns={['code', 'severity', 'recorder']}
                            empty={<EmptyList record={record} none={all.length > 0 ? t.noneShown : t.none} />}
                        />
                        <p className="text-muted-foreground text-sm">{t.source}</p>
                    </div>
                )}
            </div>
        </>
    );
}

RecordProblems.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'problems' },
    ],
});

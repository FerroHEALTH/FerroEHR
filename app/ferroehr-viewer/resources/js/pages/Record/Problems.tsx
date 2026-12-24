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
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { isActiveProblem } from '@/lib/clinical';
import { useRecorded } from '@/lib/use-recorded';
import { compositionHref, recordHref } from '@/lib/ehr';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow, Problem } from '@/types/view';

/** The problems a tab shows. */
type Shown = 'active' | 'resolved' | 'all';

/** The page's props (`handlers::record::problems`). */
type Props = { ehrId: string; record: Part<PatientRow>; problems: Part<Problem[]>; cut: boolean; now: string };

/**
 * Every problem and diagnosis of a record, newest first, with its code, onset, severity, the
 * composer who recorded it and whether it is active, under Active, Resolved and All tabs. Each row
 * opens the composition that holds it.
 */
export default function RecordProblems({ ehrId, record, cut, problems, now }: Readonly<Props>) {
    const t = useViewerMessages().problems;
    const { number } = useFormat();
    const { day } = useRecorded();
    const [shown, setShown] = useState<Shown>('active');
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const all = problems.state === 'read' ? problems.value : [];
    const active = all.filter(isActiveProblem);
    const resolved = all.filter((problem) => problem.about === null && !isActiveProblem(problem));
    const rows = { active, resolved, all }[shown];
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
                    <AboutNote about={row.original.about} />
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
        { id: 'recorder', header: t.recorder, meta: { phone: 'hide' }, cell: ({ row }) => row.original.recorder ?? '' },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) =>
                row.original.resolved === null ? (
                    <StatusBadge tone="info">{t.active}</StatusBadge>
                ) : (
                    <StatusBadge tone="neutral">{t.resolved}</StatusBadge>
                ),
        },
    ];
    const pick = (value: unknown) => {
        if (value === 'active' || value === 'resolved' || value === 'all') {
            setShown(value);
            setPage({ index: 0, size: page.size });
        }
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="problems" now={now} />
                {problems.state === 'failed' ? (
                    <FailureNote failure={problems.failure} />
                ) : (
                    <div className="flex flex-col gap-4">
                        <CutNote cut={cut} count={problems.value.length} />
                        <Tabs value={shown} onValueChange={pick}>
                            <TabsList aria-label={t.shown}>
                                <TabsTrigger value="active">{`${t.active} ${number(active.length)}`}</TabsTrigger>
                                <TabsTrigger value="resolved">{`${t.resolved} ${number(resolved.length)}`}</TabsTrigger>
                                <TabsTrigger value="all">{`${t.all} ${number(all.length)}`}</TabsTrigger>
                            </TabsList>
                        </Tabs>
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.composition ?? `${row.name ?? ''}${row.onset ?? ''}`}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            optionalColumns={['code', 'severity', 'recorder']}
                            empty={
                                <p className="text-muted-foreground text-sm">{all.length > 0 ? t.noneShown : t.none}</p>
                            }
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

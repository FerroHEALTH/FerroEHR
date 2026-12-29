// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Badge, DataTable, Input, Label, Switch, type DataTableColumn, type PageSize } from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { AddCare } from '@/components/AddCare';
import { CareStanding, Episode, type CareEpisode, type CareState } from '@/components/CareStanding';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { useRecorded } from '@/lib/use-recorded';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow } from '@/types/view';

/** One care relationship of a record (`views::care::Row`). */
type CareRow = {
    uid: string | null;
    carer: Part<string>;
    kind: string;
    role: { text: string; code: string | null } | null;
    from: string | null;
    until: string | null;
    path: 'direct' | 'team';
    state: CareState;
    accessUntil: string | null;
    episode: CareEpisode | null;
};

/** The page's props (`handlers::care::index`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    care: Part<CareRow[] | null>;
    at: string;
    /** Today in the site's time zone, where a new relationship starts. */
    today: string;
    all: boolean;
    /** Whether a relationship that ended may still give access, since the access policy was not read. */
    unsure: boolean;
    now: string;
};

/** The page of the relationship `row`, or its text alone for one the CDR gave no id. */
function CareLink({
    ehrId,
    row,
    className,
    children,
}: Readonly<{ ehrId: string; row: CareRow; className: string; children: ReactNode }>) {
    const [uid] = (row.uid ?? '').split('::');
    return uid ? (
        <Link href={recordHref(ehrId, `care/${uid}`)} className={`${className} underline-offset-4 hover:underline`}>
            {children}
        </Link>
    ) : (
        <span className={className}>{children}</span>
    );
}

/**
 * A record's care relationships: each carer with the care role, the period, the path the carer
 * holds it by and its state on the day, read for a day or with the ended ones too.
 */
export default function RecordCare({ ehrId, record, care, at, today, all, unsure, now }: Readonly<Props>) {
    const t = useViewerMessages().care;
    const { day: written } = useRecorded();
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const read = (next: { at: string; all: boolean }) =>
        router.get(recordHref(ehrId, 'care'), next.all ? next : { at: next.at }, {
            preserveScroll: true,
            preserveState: true,
            only: ['care', 'at', 'all'],
        });
    const day = (value: string | null) => (value === null ? t.open : written(value));
    const columns: DataTableColumn<CareRow>[] = [
        {
            id: 'carer',
            header: t.carer,
            cell: ({ row }) =>
                row.original.carer.state === 'read' ? (
                    <CareLink ehrId={ehrId} row={row.original} className="font-medium">
                        {row.original.carer.value}
                    </CareLink>
                ) : (
                    <CareLink ehrId={ehrId} row={row.original} className="text-muted-foreground">
                        {row.original.carer.failure.status === null
                            ? t.unreadPlain
                            : fill(t.unread, { status: row.original.carer.failure.status })}
                    </CareLink>
                ),
        },
        {
            id: 'role',
            header: t.role,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.role || row.original.episode ? (
                    <span className="flex min-w-0 flex-col">
                        {row.original.role ? (
                            <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                                {row.original.role.text}
                                {row.original.role.code ? (
                                    <Badge variant="outline" className="font-mono">
                                        {row.original.role.code}
                                    </Badge>
                                ) : null}
                            </span>
                        ) : null}
                        {row.original.episode ? (
                            <span className="text-muted-foreground text-xs">
                                {t.episode} <Episode of={row.original.episode} />
                            </span>
                        ) : null}
                    </span>
                ) : null,
        },
        {
            id: 'period',
            header: t.period,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) =>
                row.original.state === 'unreadable'
                    ? t.periodUnread
                    : fill(t.span, {
                          from: row.original.from === null ? t.open : written(row.original.from),
                          until: day(row.original.until),
                      }),
        },
        { id: 'path', header: t.path, meta: { phone: 'under' }, cell: ({ row }) => t.paths[row.original.path] },
        {
            id: 'state',
            header: t.state,
            meta: { oneLine: true },
            cell: ({ row }) => <CareStanding state={row.original.state} accessUntil={row.original.accessUntil} />,
        },
    ];
    const rows = care.state === 'read' ? (care.value ?? []) : [];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="care"
                    now={now}
                    primary={
                        care.state === 'read' && care.value !== null ? (
                            <AddCare ehrId={ehrId} today={today} />
                        ) : undefined
                    }
                />
                {care.state === 'failed' ? (
                    <FailureNote failure={care.failure} />
                ) : care.value === null ? (
                    <p className="text-muted-foreground text-sm">{t.noSubject}</p>
                ) : (
                    <div className="flex flex-col gap-3">
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.uid ?? `${row.kind} ${row.from ?? ''}`}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            filters={
                                <div className="flex flex-wrap items-center gap-4">
                                    <div className="flex items-center gap-2">
                                        <Switch
                                            id="care-ended"
                                            size="sm"
                                            aria-label={t.ended}
                                            checked={all}
                                            onCheckedChange={(checked) => read({ at, all: checked })}
                                        />
                                        <Label htmlFor="care-ended" className="font-normal">
                                            {t.ended}
                                        </Label>
                                    </div>
                                    <Label className="flex items-center gap-2 font-normal">
                                        {t.liveOn}
                                        <Input
                                            type="date"
                                            className="h-8 w-auto"
                                            value={at}
                                            onChange={(event) => {
                                                if (event.target.value !== '') read({ at: event.target.value, all });
                                            }}
                                        />
                                    </Label>
                                    <span className="text-muted-foreground text-sm">{t.line}</span>
                                </div>
                            }
                            empty={<p className="text-muted-foreground text-sm">{all ? t.noneAtAll : t.none}</p>}
                        />
                        {unsure ? <p className="text-sm">{t.unsure}</p> : null}
                        <p className="text-muted-foreground text-sm">{t.roles}</p>
                    </div>
                )}
            </div>
        </>
    );
}

RecordCare.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'care' },
    ],
});

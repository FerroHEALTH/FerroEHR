// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DataTable, StatusBadge, useFormat, useLocale, type DataTableColumn, type PageSize } from '@ferrohealth/ui';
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
import { orderStatus } from '@/lib/clinical';
import { compositionHref, recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import { useWriter } from '@/lib/writer';
import type { FrameProps } from '@/types/global';
import type { Lacking, Order, Part, PatientRow } from '@/types/view';

/** The page's props (`handlers::record::medication`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    leftOut: Part<Lacking>;
    orders: Part<Order[]>;
    unnamed: number;
    cut: boolean;
    now: string;
};

/**
 * Every medication order of a record, newest first, with its dose and timing, route, period,
 * prescriber and where it stands: what the latest step on it says, else its stop and its expiry. A
 * stopped order keeps its row. Each row opens the
 * composition that holds it.
 */
export default function RecordMedication({ ehrId, record, leftOut, cut, orders, unnamed, now }: Readonly<Props>) {
    const t = useViewerMessages().medication;
    const { writer } = useWriter();
    const { number } = useFormat();
    const { day: written } = useRecorded();
    const locale = useLocale();
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const rows = orders.state === 'read' ? orders.value : [];
    const period = (order: Order): string => {
        if (order.start && order.stop)
            return fill(t.between, { start: written(order.start), stop: written(order.stop) });
        if (order.start) return fill(t.from, { start: written(order.start) });
        if (order.stop) return fill(t.until, { stop: written(order.stop) });
        return '';
    };
    const columns: DataTableColumn<Order>[] = [
        {
            id: 'medication',
            header: t.medication,
            cell: ({ row }) => (
                <span className="flex flex-col items-start gap-1">
                    {row.original.composition ? (
                        <Link
                            href={compositionHref(ehrId, row.original.composition)}
                            className="font-medium hover:underline"
                        >
                            {row.original.medication ?? t.unnamed}
                        </Link>
                    ) : (
                        <span className="font-medium">{row.original.medication ?? t.unnamed}</span>
                    )}
                    <DraftNote draft={row.original.draft} />
                    <AboutNote about={row.original.about} />
                    <FiledUnder sections={row.original.sections} />
                </span>
            ),
        },
        {
            id: 'directions',
            header: t.directions,
            meta: { phone: 'under' },
            cell: ({ row }) => row.original.directions ?? row.original.narrative ?? t.noDirections,
        },
        {
            id: 'route',
            header: t.route,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => row.original.route ?? '',
        },
        {
            id: 'period',
            header: t.period,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => period(row.original),
        },
        {
            id: 'prescriber',
            header: t.prescriber,
            meta: { phone: 'hide' },
            cell: ({ row }) => writer(row.original.prescriber),
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => {
                const status = orderStatus(row.original, now);
                const { state } = row.original;
                const step = [state?.step, state?.at ? written(state.at) : null].filter(Boolean).join(' · ');
                return (
                    <span className="flex flex-col items-start gap-0.5">
                        <StatusBadge tone={status === 'active' ? 'ok' : status === 'unknown' ? 'warn' : 'neutral'}>
                            {t.states[status]}
                        </StatusBadge>
                        {step === '' ? null : <span className="text-muted-foreground text-xs">{step}</span>}
                        <DraftNote draft={state?.draft ?? null} />
                    </span>
                );
            },
        },
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="medication" now={now} />
                <ListLacks ehrId={ehrId} leftOut={leftOut} />
                {orders.state === 'failed' ? (
                    <FailureNote failure={orders.failure} />
                ) : (
                    <div className="flex flex-col gap-4">
                        <CutNote cut={cut} count={orders.value.length} />
                        {unnamed > 0 ? (
                            <p className="text-sm">{counted(locale, unnamed, t.unnamedSteps, number(unnamed))}</p>
                        ) : null}
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => String(rows.indexOf(row))}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            optionalColumns={['route', 'prescriber']}
                            empty={<EmptyList record={record} none={t.none} />}
                        />
                        <p className="text-muted-foreground text-sm">{t.source}</p>
                    </div>
                )}
            </div>
        </>
    );
}

RecordMedication.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'medication' },
    ],
});

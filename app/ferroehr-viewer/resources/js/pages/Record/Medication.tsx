// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DataTable, StatusBadge, type DataTableColumn, type PageSize } from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
import { useState } from 'react';

import { CutNote } from '@/components/CutNote';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { isActiveOrder } from '@/lib/clinical';
import { useRecorded } from '@/lib/use-recorded';
import { compositionHref, recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Order, Part, PatientRow } from '@/types/view';

/** The page's props (`handlers::record::medication`). */
type Props = { ehrId: string; record: Part<PatientRow>; orders: Part<Order[]>; cut: boolean; now: string };

/**
 * Every medication order of a record, newest first, with its dose and timing, route, period,
 * prescriber and whether it is active. A stopped order keeps its row. Each row opens the
 * composition that holds it.
 */
export default function RecordMedication({ ehrId, record, cut, orders, now }: Readonly<Props>) {
    const t = useViewerMessages().medication;
    const { day } = useRecorded();
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const rows = orders.state === 'read' ? orders.value : [];
    const period = (order: Order): string => {
        if (order.start && order.stop) return fill(t.between, { start: day(order.start), stop: day(order.stop) });
        if (order.start) return fill(t.from, { start: day(order.start) });
        if (order.stop) return fill(t.until, { stop: day(order.stop) });
        return '';
    };
    const columns: DataTableColumn<Order>[] = [
        {
            id: 'medication',
            header: t.medication,
            cell: ({ row }) =>
                row.original.composition ? (
                    <Link
                        href={compositionHref(ehrId, row.original.composition)}
                        className="font-medium hover:underline"
                    >
                        {row.original.medication ?? t.unnamed}
                    </Link>
                ) : (
                    <span className="font-medium">{row.original.medication ?? t.unnamed}</span>
                ),
        },
        {
            id: 'directions',
            header: t.directions,
            meta: { phone: 'under' },
            cell: ({ row }) => row.original.directions ?? t.noDirections,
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
            cell: ({ row }) => row.original.prescriber ?? '',
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) =>
                isActiveOrder(row.original, now) ? (
                    <StatusBadge tone="ok">{t.active}</StatusBadge>
                ) : (
                    <StatusBadge tone="neutral">{t.stopped}</StatusBadge>
                ),
        },
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="medication" now={now} />
                {orders.state === 'failed' ? (
                    <FailureNote failure={orders.failure} />
                ) : (
                    <div className="flex flex-col gap-4">
                        <CutNote cut={cut} count={orders.value.length} />
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.composition ?? `${row.medication ?? ''}${row.start ?? ''}`}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            optionalColumns={['route', 'prescriber']}
                            empty={<p className="text-muted-foreground text-sm">{t.none}</p>}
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

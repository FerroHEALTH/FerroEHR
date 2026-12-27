// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    DataTable,
    DataTableDateRange,
    DataTableFacet,
    LoggedNote,
    PageHeader,
    StatusBadge,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { ByCommand } from '@/components/ByCommand';
import { Codes } from '@/components/Codes';
import { ExportFailure, useDownload } from '@/components/ExportResult';
import { FailureNote } from '@/components/FailureNote';
import { PatientCell, type Subject } from '@/components/PatientCell';
import { PatientFilter } from '@/components/PatientFilter';
import { useViewerMessages } from '@/lang';
import { tones, type Action, type Outcome } from '@/lib/audit';
import { counted, fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One record of the page (`views::audit::Row`). */
type Row = {
    id: string | null;
    recorded: string;
    principal: string | null;
    operation: string | null;
    action: Action | null;
    outcome: Outcome | null;
    subject: Subject;
};

/** What the page shows (`views::audit::Filters`). */
type Filters = {
    from: string;
    to: string;
    failures: boolean;
    action: Action | null;
    principal: string | null;
    page: number;
    size: PageSize;
};

/** The page's props (`views::audit::Trail`). */
type Trail = {
    filters: Filters;
    patient: { ehrId: string; subject: Subject; naming: 'named' | 'nobody' | 'shared' } | null;
    listing: Part<{ rows: Row[]; total: number }>;
};

/** The actions the facet offers, in the order FHIR lists them. */
const actions: readonly Action[] = ['C', 'R', 'U', 'D', 'E'];

/**
 * The audit trail: the CDR's audit records of a range of days, read through IHE ITI-81, a page at
 * a time, filtered by principal, outcome and action, each patient by name, birth date and sex with the masked
 * subject id. Reading it is itself logged.
 */
export default function AuditTrail({ trail }: Readonly<{ trail: Trail }>) {
    const t = useViewerMessages().audit;
    const { number, moment, dayRange } = useFormat();
    /** What an empty trail of one patient says, by how the record names them. */
    const empty = { named: t.none, nobody: t.noIdentifier, shared: t.sharedIdentifier };
    const locale = useLocale();
    const { filters, patient, listing } = trail;
    const { busy, failure, save } = useDownload();
    const read = listing.state === 'read' ? listing.value : null;
    const [principal, setPrincipal] = useState(filters.principal ?? '');

    // The days and filters a search narrows by, the same for the page and its export.
    const narrowed = (next: Filters): Record<string, string> => ({
        from: next.from,
        to: next.to,
        ...(next.failures ? { failures: 'true' } : {}),
        ...(next.action ? { action: next.action } : {}),
        ...(next.principal ? { principal: next.principal } : {}),
    });

    // One patient's trail is asked with the record in the body, so no address names it.
    const visit = (changed: Partial<Filters>, ehrId: string | null = patient?.ehrId ?? null) => {
        const next = { ...filters, page: 0, ...changed };
        const query = { ...narrowed(next), page: String(next.page), size: String(next.size) };
        if (ehrId === null) router.get('/audit', query);
        else router.post(`/audit?${new URLSearchParams(query).toString()}`, { ehrId });
    };

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'time',
            header: t.time,
            meta: { oneLine: true },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.id ? (
                    <Link href={`/audit/${row.original.id}`} className="font-medium tabular-nums hover:underline">
                        {moment(row.original.recorded)}
                    </Link>
                ) : (
                    <span className="tabular-nums">{moment(row.original.recorded)}</span>
                ),
        },
        {
            id: 'principal',
            header: t.principal,
            enableSorting: false,
            cell: ({ row }) => row.original.principal ?? '',
            meta: { phone: 'under' },
        },
        {
            id: 'event',
            header: t.event,
            enableSorting: false,
            cell: ({ row }) =>
                row.original.operation ? (
                    <code className="font-mono text-xs">
                        <Codes codes={[row.original.operation]} />
                    </code>
                ) : (
                    ''
                ),
            meta: { phone: 'hide' },
        },
        {
            id: 'action',
            header: t.action,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (row.original.action ? t.actions[row.original.action] : ''),
        },
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => <PatientCell subject={row.original.subject} />,
        },
        {
            id: 'outcome',
            header: t.outcome,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.outcome ? (
                    <StatusBadge tone={tones[row.original.outcome]}>{t.outcomes[row.original.outcome]}</StatusBadge>
                ) : (
                    ''
                ),
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        // A user the CDR lets read the trail may export it; any other read shows no button.
                        read && (!patient || patient.naming === 'named') ? (
                            <Button
                                type="button"
                                variant="outline"
                                disabled={busy}
                                onClick={() =>
                                    save({
                                        action: `/audit/export?${new URLSearchParams(narrowed(filters)).toString()}`,
                                        run: { ehrId: patient?.ehrId ?? null },
                                    })
                                }
                            >
                                <DownloadIcon aria-hidden="true" />
                                {t.export}
                            </Button>
                        ) : undefined
                    }
                />
                <ByCommand line={t.byCommand} commands={['ferroehr audit-delivery']} />
                <ExportFailure failure={failure} />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.id ?? `${row.recorded}-${row.principal ?? ''}-${row.operation ?? ''}`}
                    page={{ index: filters.page, size: filters.size, total: read?.total ?? 0 }}
                    sorting={[]}
                    search={{
                        kind: 'submit',
                        value: principal,
                        onChange: setPrincipal,
                        onSubmit: (value) => visit({ principal: value.trim() || null }),
                        placeholder: t.principalSearch,
                    }}
                    filters={
                        <>
                            <DataTableDateRange
                                title={t.days}
                                value={{ from: filters.from, to: filters.to }}
                                onChange={(range) =>
                                    range
                                        ? visit({ from: range.from, to: range.to })
                                        : patient
                                          ? router.post('/audit', { ehrId: patient.ehrId })
                                          : router.get('/audit')
                                }
                                clearLabel={t.clearFilter}
                            />
                            <DataTableFacet
                                title={t.outcome}
                                options={[{ value: 'failures', label: t.failures }]}
                                selected={filters.failures ? ['failures'] : []}
                                onChange={(selected) => visit({ failures: selected.includes('failures') })}
                                clearLabel={t.clearFilter}
                            />
                            <DataTableFacet
                                title={t.action}
                                options={actions.map((action) => ({ value: action, label: t.actions[action] }))}
                                selected={filters.action ? [filters.action] : []}
                                onChange={(selected) =>
                                    visit({
                                        action: actions.find((action) => action === selected.at(-1)) ?? null,
                                    })
                                }
                                clearLabel={t.clearFilter}
                            />
                            <PatientFilter chosen={patient?.subject ?? null} onChoose={(ehrId) => visit({}, ehrId)} />
                        </>
                    }
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit({ page: index, size })}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{patient ? empty[patient.naming] : t.none}</p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                <div className="flex flex-col gap-1">
                    {read ? (
                        <p className="text-muted-foreground text-sm">
                            {fill(t.countOn, {
                                count: counted(locale, read.total, t.count, number(read.total)),
                                days: dayRange(filters.from, filters.to),
                            })}
                        </p>
                    ) : null}
                    <LoggedNote>{t.logged}</LoggedNote>
                </div>
            </div>
        </>
    );
}

AuditTrail.layout = (): FrameProps => ({ crumbs: [{ nav: 'audit' }] });

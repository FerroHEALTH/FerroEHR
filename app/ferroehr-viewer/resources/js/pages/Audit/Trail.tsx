// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    DataTableDateRange,
    DataTableFacet,
    LoggedNote,
    PageHeader,
    StatusBadge,
    buttonVariants,
    dateWriter,
    useFormat,
    useLocale,
    utcDay,
    type DataTableColumn,
    type PageSize,
    type Tone,
} from '@ferrohealth/ui';
import { Head, router, usePage } from '@inertiajs/react';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { Codes } from '@/components/Codes';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** An `AuditEvent.action` (`cdr::audit::Action`). */
type Action = 'C' | 'R' | 'U' | 'D' | 'E';

/** An `AuditEvent.outcome` (`cdr::audit::Outcome`). */
type Outcome = '0' | '4' | '8' | '12';

/** The patient a record names, as the patient list answers it (`views::audit::Subject`). */
type Subject =
    | { state: 'none' }
    | {
          state: 'known';
          person: { name: string | null; birthDate: string | null; sex: string | null; subjectLast: string | null };
      }
    | { state: 'unlisted' }
    | { state: 'unread' };

/** One record of the page (`views::audit::Row`). */
type Row = {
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
type Trail = { filters: Filters; listing: Part<{ rows: Row[]; total: number }> };

/** The tone each outcome draws in. */
const tones: Record<Outcome, Tone> = { '0': 'ok', '4': 'warn', '8': 'bad', '12': 'bad' };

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
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A date of birth is a calendar day, so it is written in no time zone of its own.
    const born = dateWriter(locale, 'UTC', preferences.dateFormat);
    const { filters, listing } = trail;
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

    const visit = (changed: Partial<Filters>) => {
        const next = { ...filters, page: 0, ...changed };
        router.get('/audit', { ...narrowed(next), page: next.page, size: next.size });
    };

    const exported = `/audit/export?${new URLSearchParams(narrowed(filters)).toString()}`;

    const patient = (subject: Subject) => {
        switch (subject.state) {
            case 'none':
                return '';
            case 'unlisted':
                return <span className="text-muted-foreground">{t.unlisted}</span>;
            case 'unread':
                return <span className="text-muted-foreground">{t.unread}</span>;
            case 'known': {
                const { name, birthDate, sex, subjectLast } = subject.person;
                const line = [
                    sex,
                    birthDate ? born.date(utcDay(birthDate)) : null,
                    subjectLast ? `•••• ${subjectLast}` : null,
                ].filter(Boolean);
                return (
                    <span className="flex flex-col">
                        <span className="font-medium">{name ?? t.noCard}</span>
                        {line.length > 0 ? (
                            <span className="text-muted-foreground text-xs">{line.join(' · ')}</span>
                        ) : null}
                    </span>
                );
            }
        }
    };

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'time',
            header: t.time,
            meta: { oneLine: true },
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{moment(row.original.recorded)}</span>,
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
        { id: 'patient', header: t.patient, enableSorting: false, cell: ({ row }) => patient(row.original.subject) },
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
                        read ? (
                            <a href={exported} download className={buttonVariants({ variant: 'outline' })}>
                                <DownloadIcon aria-hidden="true" />
                                {t.export}
                            </a>
                        ) : undefined
                    }
                />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => `${row.recorded}-${row.principal ?? ''}-${row.operation ?? ''}`}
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
                                    range ? visit({ from: range.from, to: range.to }) : router.get('/audit')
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
                        </>
                    }
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit({ page: index, size })}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{t.none}</p>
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

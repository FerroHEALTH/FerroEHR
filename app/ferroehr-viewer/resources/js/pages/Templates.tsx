// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    DataTableFacet,
    PageHeader,
    type DataTableColumn,
    type PageSize,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { DefinitionId } from '@/components/DefinitionId';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted } from '@/lib/format';
import { templateHref } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Adl, Part, TemplateRow } from '@/types/view';

/** A page of the list (`views::templates::Listing`). */
type Listing = { rows: TemplateRow[]; total: number; index: number; size: PageSize };

/** The page's props (`views::templates::Templates`). */
type Templates = { search: string; adl: Adl | null; inUse: boolean | null; listing: Part<Listing> };

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/** The template list: the CDR's ADL 1.4 and ADL 2 templates with what they use and what uses them. */
export default function TemplatesPage({ templates }: Readonly<{ templates: Templates }>) {
    const t = useViewerMessages().templates;
    const { number, date } = useFormat();
    const locale = useLocale();
    const [term, setTerm] = useState(templates.search);
    const { listing, search, adl, inUse } = templates;
    const read = listing.state === 'read' ? listing.value : null;

    const visit = (q: string, page = 0, size?: PageSize, kept = { adl, inUse }) =>
        router.get(
            '/templates',
            {
                q: q === '' ? undefined : q,
                adl: kept.adl ?? undefined,
                inUse: kept.inUse ?? undefined,
                page: page === 0 ? undefined : page,
                size,
            },
            { preserveState: true },
        );
    const counter = (value: number | null) =>
        value === null ? (
            <span className="text-muted-foreground" title={t.unknownTitle}>
                {t.unknown}
            </span>
        ) : (
            <span className="tabular-nums">{number(value)}</span>
        );

    const columns: DataTableColumn<TemplateRow>[] = [
        {
            id: 'id',
            header: t.id,
            enableSorting: false,
            cell: ({ row }) => (
                <Link href={templateHref(row.original.id)} className="font-mono text-sm font-medium hover:underline">
                    <DefinitionId id={row.original.id} />
                </Link>
            ),
        },
        {
            id: 'concept',
            header: t.concept,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => row.original.concept,
        },
        {
            id: 'adl',
            header: t.adl,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => `ADL ${row.original.adl}`,
        },
        {
            id: 'archetypes',
            header: t.archetypes,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => counter(row.original.archetypes),
        },
        {
            id: 'compositions',
            header: t.compositions,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => counter(row.original.compositions),
        },
        {
            id: 'uploaded',
            header: t.uploaded,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => date(row.original.uploaded),
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => `${row.adl} ${row.id}`}
                    page={read ? { index: read.index, size: read.size, total: read.total } : firstPage}
                    sorting={[]}
                    search={{
                        kind: 'submit',
                        value: term,
                        onChange: setTerm,
                        onSubmit: (value) => visit(value.trim()),
                        placeholder: t.search,
                    }}
                    filters={
                        <>
                            <DataTableFacet
                                title={t.adl}
                                options={[
                                    { value: '1.4', label: 'ADL 1.4' },
                                    { value: '2', label: 'ADL 2' },
                                ]}
                                selected={adl ? [adl] : []}
                                onChange={(selected) => {
                                    // One release at a time, so the newest choice replaces the last.
                                    const chosen = (selected.find((value) => value !== adl) ?? null) as Adl | null;
                                    visit(search, 0, read?.size, { adl: chosen, inUse });
                                }}
                                clearLabel={t.clearFilter}
                            />
                            <DataTableFacet
                                title={t.inUse}
                                options={[
                                    { value: 'yes', label: t.used },
                                    { value: 'no', label: t.unused },
                                ]}
                                selected={inUse === null ? [] : [inUse ? 'yes' : 'no']}
                                onChange={(selected) => {
                                    const was = inUse === null ? null : inUse ? 'yes' : 'no';
                                    const chosen = selected.find((value) => value !== was) ?? null;
                                    visit(search, 0, read?.size, {
                                        adl,
                                        inUse: chosen === null ? null : chosen === 'yes',
                                    });
                                }}
                                clearLabel={t.clearFilter}
                            />
                        </>
                    }
                    rowActions={(row) => [{ id: 'open', label: t.open, href: templateHref(row.id) }]}
                    optionalColumns={['concept', 'archetypes', 'compositions', 'uploaded']}
                    hiddenColumns={[]}
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(search, index, size)}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">
                                {search === '' && adl === null && inUse === null ? t.none : t.noMatch}
                            </p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                {read ? (
                    <p className="text-muted-foreground text-sm">
                        {counted(locale, read.total, t.count, number(read.total))}
                    </p>
                ) : null}
            </div>
        </>
    );
}

TemplatesPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'definitions' }, { nav: 'templates' }] });

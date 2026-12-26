// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    DataTable,
    PageHeader,
    type DataTableColumn,
    type PageSize,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { UploadIcon } from 'lucide-react';
import { useState } from 'react';

import { AdlFilter } from '@/components/DefinitionFilters';
import { DefinitionId } from '@/components/DefinitionId';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { archetypeHref } from '@/lib/archetype';
import { counted } from '@/lib/format';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Adl, ArchetypeRow, Part } from '@/types/view';

/** A page of the list (`views::templates::Listing`). */
type Listing = { rows: ArchetypeRow[]; total: number; index: number; size: PageSize };

/** The page's props (`views::archetypes::Archetypes`). */
type Archetypes = { search: string; adl: Adl | null; listing: Part<Listing> };

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/** The archetype list: the CDR's ADL 1.4 and ADL 2 archetypes, by id. */
export default function ArchetypesPage({ archetypes }: Readonly<{ archetypes: Archetypes }>) {
    const t = useViewerMessages().archetypes;
    const { definitions } = useReach();
    const { number } = useFormat();
    const locale = useLocale();
    const [term, setTerm] = useState(archetypes.search);
    const { listing, search, adl } = archetypes;
    const read = listing.state === 'read' ? listing.value : null;

    const visit = (q: string, page = 0, size?: PageSize, kept = adl) =>
        router.get(
            '/archetypes',
            {
                q: q === '' ? undefined : q,
                adl: kept ?? undefined,
                page: page === 0 ? undefined : page,
                size,
            },
            { preserveState: true },
        );

    const columns: DataTableColumn<ArchetypeRow>[] = [
        {
            id: 'id',
            header: t.id,
            enableSorting: false,
            cell: ({ row }) => (
                <Link href={archetypeHref(row.original.id)} className="font-mono text-sm font-medium hover:underline">
                    <DefinitionId id={row.original.id} />
                </Link>
            ),
        },
        {
            id: 'adl',
            header: t.adl,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => `ADL ${row.original.adl}`,
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        definitions ? (
                            <Link href="/archetypes/upload" className={buttonVariants()}>
                                <UploadIcon aria-hidden="true" />
                                {t.upload}
                            </Link>
                        ) : undefined
                    }
                />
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
                        <AdlFilter adl={adl} words={t} onChange={(next) => visit(search, 0, read?.size, next)} />
                    }
                    rowActions={(row) => [{ id: 'open', label: t.open, href: archetypeHref(row.id) }]}
                    optionalColumns={[]}
                    hiddenColumns={[]}
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(search, index, size)}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">
                                {search === '' && adl === null ? t.none : t.noMatch}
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

ArchetypesPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'definitions' }, { nav: 'archetypes' }] });

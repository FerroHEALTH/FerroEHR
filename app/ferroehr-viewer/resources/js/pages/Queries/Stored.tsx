// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    DataTableFacet,
    PageHeader,
    buttonVariants,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, usePage } from '@inertiajs/react';
import { PlusIcon } from 'lucide-react';
import { useState } from 'react';

import { DeleteQueryVersion } from '@/components/DeleteQueryVersion';
import { Codes } from '@/components/Codes';
import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { copyQualified, storedHref, written } from '@/lib/stored';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One stored query of the list, by its latest version (`views::stored::Listed`). */
type StoredListed = {
    qualified: string;
    namespace: string | null;
    name: string;
    version: string;
    versions: number;
    parameters: string[];
    saved: string;
};

/** The page's props (`handlers::stored::index`). */
type Props = { queries: Part<StoredListed[]> };

/**
 * Every stored query of the CDR by namespace and name, each with its latest version, how many
 * versions it has, its parameters and when it was saved; filtered and paged in the browser.
 */
export default function StoredQueries({ queries }: Readonly<Props>) {
    const t = useViewerMessages().stored;
    const { administrator } = useReach();
    const { number, moment } = useFormat();
    const locale = useLocale();
    const { errors } = usePage().props as { errors?: Partial<Record<string, string>> };
    const [filter, setFilter] = useState('');
    const [namespaces, setNamespaces] = useState<string[]>([]);
    const [parameters, setParameters] = useState<string[]>([]);
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const [deleting, setDeleting] = useState<StoredListed | null>(null);
    const all = queries.state === 'read' ? queries.value : [];
    const namespaceOf = (row: StoredListed) => row.namespace ?? t.noNamespace;
    const term = filter.trim().toLowerCase();
    const rows = all.filter(
        (row) =>
            (namespaces.length === 0 || namespaces.includes(namespaceOf(row))) &&
            (parameters.length === 0 || parameters.some((name) => row.parameters.includes(name))) &&
            (term === '' || row.qualified.toLowerCase().includes(term)),
    );
    const shown = rows.slice(page.index * page.size, (page.index + 1) * page.size);
    const kinds = [...new Set(all.map(namespaceOf))].sort();
    const taken = [...new Set(all.flatMap((row) => row.parameters))].sort();

    const columns: DataTableColumn<StoredListed>[] = [
        {
            id: 'name',
            header: t.name,
            cell: ({ row }) => (
                <Link href={storedHref(row.original.qualified)} className="font-medium hover:underline">
                    {row.original.name}
                </Link>
            ),
        },
        {
            id: 'namespace',
            header: t.namespace,
            meta: { phone: 'under' },
            cell: ({ row }) => (
                <span className="font-mono text-sm">
                    <Codes codes={row.original.namespace ? [row.original.namespace] : []} />
                </span>
            ),
        },
        {
            id: 'version',
            header: t.version,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => <span className="tabular-nums">{row.original.version}</span>,
        },
        {
            id: 'versions',
            header: () => <span className="block text-right">{t.versions}</span>,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) => (
                <span className="text-muted-foreground block text-right tabular-nums">
                    {number(row.original.versions)}
                </span>
            ),
        },
        {
            id: 'parameters',
            header: t.parameters,
            meta: { phone: 'hide' },
            cell: ({ row }) => (
                <span className="text-muted-foreground font-mono text-sm">{written(row.original.parameters)}</span>
            ),
        },
        {
            id: 'saved',
            header: t.saved,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => <span className="text-muted-foreground">{moment(row.original.saved)}</span>,
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RefusalAlert code={errors?.cdr} />
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        <Link href="/queries/aql" className={buttonVariants()}>
                            <PlusIcon aria-hidden="true" />
                            {t.newQuery}
                        </Link>
                    }
                />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={shown}
                    rowId={(row) => row.qualified}
                    page={{ index: page.index, size: page.size, total: rows.length }}
                    sorting={[]}
                    search={{
                        kind: 'live',
                        value: filter,
                        onChange: (value) => {
                            setFilter(value);
                            setPage({ ...page, index: 0 });
                        },
                        placeholder: t.filter,
                    }}
                    filters={
                        <>
                            <DataTableFacet
                                title={t.namespace}
                                options={kinds.map((value) => ({
                                    value,
                                    label: value,
                                    count: all.filter((row) => namespaceOf(row) === value).length,
                                }))}
                                selected={namespaces}
                                onChange={(selected) => {
                                    setNamespaces(selected);
                                    setPage({ ...page, index: 0 });
                                }}
                                clearLabel={t.clear}
                            />
                            <DataTableFacet
                                title={t.parameters}
                                options={taken.map((name) => ({
                                    value: name,
                                    label: `$${name}`,
                                    count: all.filter((row) => row.parameters.includes(name)).length,
                                }))}
                                selected={parameters}
                                onChange={(selected) => {
                                    setParameters(selected);
                                    setPage({ ...page, index: 0 });
                                }}
                                clearLabel={t.clear}
                            />
                        </>
                    }
                    onSortingChange={() => undefined}
                    onPageChange={setPage}
                    rowActions={(row) => [
                        { id: 'run', label: t.run, href: storedHref(row.qualified, 'run') },
                        {
                            id: 'open',
                            label: t.openInQuery,
                            href: `/queries/aql?from=${encodeURIComponent(row.qualified)}`,
                        },
                        { id: 'versions', label: t.versions, href: storedHref(row.qualified, 'versions') },
                        { id: 'copy', label: t.copyName, onSelect: () => copyQualified(row.qualified, t.copied) },
                        ...(administrator
                            ? [
                                  {
                                      id: 'delete',
                                      label: t.deleteVersion,
                                      destructive: true,
                                      onSelect: () => setDeleting(row),
                                  },
                              ]
                            : []),
                    ]}
                    empty={
                        queries.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{all.length === 0 ? t.none : t.noMatch}</p>
                        ) : (
                            <FailureNote failure={queries.failure} />
                        )
                    }
                />
                {queries.state === 'read' ? (
                    <p className="text-muted-foreground text-sm">
                        {fill(t.count, {
                            queries: counted(locale, all.length, t.queries, number(all.length)),
                            namespaces: counted(locale, kinds.length, t.namespaces, number(kinds.length)),
                        })}
                    </p>
                ) : null}
            </div>
            {deleting ? (
                <DeleteQueryVersion
                    qualified={deleting.qualified}
                    version={deleting.version}
                    kept={null}
                    open
                    onOpenChange={(open) => {
                        if (!open) setDeleting(null);
                    }}
                />
            ) : null}
        </>
    );
}

StoredQueries.layout = (): FrameProps => ({ crumbs: [{ nav: 'storedQueries' }] });

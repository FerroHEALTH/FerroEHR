// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    CopyButton,
    DataTable,
    Field,
    FieldLabel,
    Input,
    PageHeader,
    type DataTableColumn,
    type PageSize,
    StatusBadge,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { NetworkIcon, SearchIcon } from 'lucide-react';
import { useState } from 'react';

import { CodeSystemField } from '@/components/CodeSystemField';
import { type Fact, FactGrid } from '@/components/FactGrid';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { hierarchyHref, lookUpHref } from '@/lib/terminology';
import type { FrameProps } from '@/types/global';
import type { Concept, Part } from '@/types/view';

/** One concept found (`cdr::terminology::Found`). */
type Found = { code: string; text: string | null; inactive: boolean | null };

/** The page's props (`views::terminology::LookUp`). */
type LookUp = {
    system: string;
    term: string;
    matches: Part<{ rows: Found[]; total: number | null; index: number; size: PageSize }> | null;
    concept: Part<Concept> | null;
};

/** A concept with its names and how many concepts stand around it. */
function ConceptCard({ system, concept }: Readonly<{ system: string; concept: Concept }>) {
    const t = useViewerMessages().lookUp;
    const { number } = useFormat();
    const around = (label: string, id: string, neighbours: Concept['parents']): Fact[] =>
        neighbours.length === 0
            ? []
            : [
                  {
                      id,
                      label,
                      value:
                          neighbours.length > 4
                              ? number(neighbours.length)
                              : neighbours.map((neighbour) => neighbour.text ?? neighbour.code).join(', '),
                  },
              ];
    return (
        <Card>
            <CardHeader>
                <CardTitle>
                    <span className="font-mono">{concept.code}</span> {concept.text ?? t.noText}
                </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                <FactGrid
                    facts={[
                        ...concept.designations.map((designation, index) => ({
                            id: `designation ${index}`,
                            label:
                                designation.use ??
                                (designation.language ? fill(t.language, { language: designation.language }) : t.name),
                            value: designation.text,
                        })),
                        ...around(t.parents, 'parents', concept.parents),
                        ...around(t.children, 'children', concept.children),
                    ]}
                />
                <div className="flex flex-wrap gap-2">
                    <Link
                        href={hierarchyHref(system, concept.code)}
                        className={buttonVariants({ variant: 'outline', size: 'sm' })}
                    >
                        <NetworkIcon aria-hidden="true" />
                        {t.hierarchy}
                    </Link>
                    <CopyButton text={concept.code} label={t.copy} />
                </div>
            </CardContent>
        </Card>
    );
}

/** The look-up of a code or a text in a code system, and one concept of it. */
export default function Terminology({ terminology }: Readonly<{ terminology: LookUp }>) {
    const t = useViewerMessages().lookUp;
    const { number } = useFormat();
    const locale = useLocale();
    const [system, setSystem] = useState(terminology.system);
    const [term, setTerm] = useState(terminology.term);
    const { matches, concept } = terminology;
    const read = matches?.state === 'read' ? matches.value : null;

    const visit = (query: { system: string; q: string }, page = 0, size?: PageSize) =>
        router.get(
            '/terminology',
            { system: query.system, q: query.q, page: page === 0 ? undefined : page, size },
            { preserveState: true },
        );
    const openHref = (code: string) =>
        `${lookUpHref(terminology.system, code)}&${new URLSearchParams({
            q: terminology.term,
            ...(read && read.index > 0 ? { page: String(read.index) } : {}),
            ...(read ? { size: String(read.size) } : {}),
        }).toString()}`;

    const columns: DataTableColumn<Found>[] = [
        {
            id: 'code',
            header: t.code,
            meta: { oneLine: true },
            enableSorting: false,
            cell: ({ row }) => (
                <Link href={openHref(row.original.code)} className="font-mono text-sm font-medium hover:underline">
                    {row.original.code}
                </Link>
            ),
        },
        {
            id: 'text',
            header: t.text,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => row.original.text ?? <span className="text-muted-foreground">{t.noText}</span>,
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.inactive === null ? null : (
                    <StatusBadge tone={row.original.inactive ? 'neutral' : 'ok'}>
                        {row.original.inactive ? t.inactive : t.active}
                    </StatusBadge>
                ),
        },
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <form
                    className="flex flex-wrap items-end gap-3"
                    onSubmit={(event) => {
                        event.preventDefault();
                        visit({ system: system.trim(), q: term.trim() });
                    }}
                >
                    <CodeSystemField value={system} onChange={setSystem} />
                    <Field className="min-w-0 flex-1 sm:min-w-64">
                        <FieldLabel htmlFor="term">{t.term}</FieldLabel>
                        <Input
                            id="term"
                            type="search"
                            value={term}
                            onChange={(event) => setTerm(event.target.value)}
                            required
                        />
                    </Field>
                    <Button type="submit">
                        <SearchIcon aria-hidden="true" />
                        {t.look}
                    </Button>
                </form>
                <div className="flex flex-wrap items-start gap-6">
                    {matches ? (
                        <section className="flex min-w-0 flex-[3_1_30rem] flex-col gap-2">
                            <h2 className="text-base font-semibold">{t.matches}</h2>
                            {matches.state === 'failed' ? (
                                <FailureNote failure={matches.failure} explain={t.unserved} />
                            ) : (
                                <>
                                    {matches.value.total === null ? null : (
                                        <p className="text-muted-foreground text-sm">
                                            {counted(locale, matches.value.total, t.count, number(matches.value.total))}
                                        </p>
                                    )}
                                    <DataTable
                                        caption={t.matches}
                                        columns={columns}
                                        rows={matches.value.rows}
                                        rowId={(row) => row.code}
                                        page={{
                                            index: matches.value.index,
                                            size: matches.value.size,
                                            // Without a total, a full page is followed by another.
                                            total:
                                                matches.value.total ??
                                                matches.value.index * matches.value.size +
                                                    matches.value.rows.length +
                                                    (matches.value.rows.length === matches.value.size ? 1 : 0),
                                        }}
                                        sorting={[]}
                                        rowActions={(row) => [{ id: 'open', label: t.open, href: openHref(row.code) }]}
                                        onSortingChange={() => undefined}
                                        onPageChange={({ index, size }) =>
                                            visit({ system: terminology.system, q: terminology.term }, index, size)
                                        }
                                        empty={<p className="text-muted-foreground text-sm">{t.none}</p>}
                                    />
                                </>
                            )}
                        </section>
                    ) : null}
                    {concept ? (
                        <div className="min-w-0 flex-[2_1_20rem]">
                            {concept.state === 'read' ? (
                                <ConceptCard system={terminology.system} concept={concept.value} />
                            ) : (
                                <FailureNote failure={concept.failure} />
                            )}
                        </div>
                    ) : null}
                </div>
            </div>
        </>
    );
}

Terminology.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'terminology' }, { nav: 'lookUp' }],
});

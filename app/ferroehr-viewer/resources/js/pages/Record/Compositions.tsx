// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    DataTable,
    DataTableFacet,
    toast,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { Codes } from '@/components/Codes';
import { EmptyList } from '@/components/ArchivedNote';
import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { ComposedTime } from '@/components/ComposedTime';
import { ListLacks } from '@/components/LeftOutNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { archivedSince, compositionHref, recordHref } from '@/lib/ehr';
import { counted } from '@/lib/format';
import { askedOf, pickedOf, useWriter } from '@/lib/writer';
import type { FrameProps } from '@/types/global';
import type { CompositionRow, Lacking, Part, PatientRow } from '@/types/view';

/** One composition of the page. */
type Row = CompositionRow;

/** A page of the list (`views::compositions::Listing`). */
type Listing = { rows: Row[]; total: number; index: number; size: PageSize };

/** The values each filter offers (`views::compositions::Options`). */
type Options = { templates: string[]; composers: string[] };

/** The page's props (`views::compositions::Compositions`). */
type Compositions = {
    search: string;
    templates: string[];
    composers: string[];
    patient: boolean;
    listing: Part<Listing>;
    options: Part<Options>;
};

/** What narrows the list, as the page posts it. */
type Narrowing = { q: string; template: string[]; composer: string[]; patient: boolean };

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/**
 * A record's compositions, newest first, with the template, the composer, the start of the context
 * and the version of each, narrowed by a part of the name, the templates and the composers. A
 * narrowing travels in a POST body, so no name reaches an address.
 */
export default function RecordCompositions({
    ehrId,
    leftOut,
    record,
    compositions,
    now,
}: Readonly<{
    ehrId: string;
    record: Part<PatientRow>;
    leftOut: Part<Lacking>;
    compositions: Compositions;
    now: string;
}>) {
    const t = useViewerMessages().compositions;
    const { number } = useFormat();
    const { writer, choices } = useWriter();
    const locale = useLocale();
    const [term, setTerm] = useState(compositions.search);
    const { listing, options } = compositions;
    const read = listing.state === 'read' ? listing.value : null;
    const narrowing: Narrowing = {
        q: compositions.search,
        template: compositions.templates,
        composer: compositions.composers,
        patient: compositions.patient,
    };
    const narrowed =
        narrowing.q !== '' || narrowing.template.length > 0 || narrowing.composer.length > 0 || narrowing.patient;

    const visit = (next: Narrowing, page = 0, size?: PageSize) => {
        const href = recordHref(ehrId, 'compositions');
        if (next.q === '' && next.template.length === 0 && next.composer.length === 0 && !next.patient)
            router.get(href, size ? { page, size } : {});
        else router.post(href, { ...next, page, size });
    };
    const facet = (values: string[]) => values.map((value) => ({ value, label: value }));

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'composition',
            header: t.composition,
            enableSorting: false,
            cell: ({ row }) => (
                <span className="flex flex-col items-start gap-1">
                    {row.original.uid ? (
                        <Link href={compositionHref(ehrId, row.original.uid)} className="font-medium hover:underline">
                            {row.original.name ?? t.unnamed}
                        </Link>
                    ) : (
                        <span className="font-medium">{row.original.name ?? t.unnamed}</span>
                    )}
                    <DraftNote draft={row.original.draft} />
                </span>
            ),
        },
        {
            id: 'template',
            header: t.template,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (
                <span className="text-muted-foreground font-mono text-[13px]">
                    <Codes codes={row.original.template ? [row.original.template] : []} />
                </span>
            ),
        },
        {
            id: 'composer',
            header: t.composer,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => writer(row.original.composer),
        },
        {
            id: 'start',
            header: t.start,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (
                <span className="text-muted-foreground">
                    <ComposedTime start={row.original.start} committed={row.original.committed} />
                </span>
            ),
        },
        {
            id: 'version',
            header: t.version,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.version !== null ? (
                    <span className="text-muted-foreground tabular-nums">v{row.original.version}</span>
                ) : (
                    ''
                ),
        },
    ];

    const title = record.state === 'read' ? (record.value.name ?? t.unnamed) : t.unnamed;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="compositions"
                    now={now}
                    primary={
                        <Link href={recordHref(ehrId, 'compositions/new')} className={buttonVariants()}>
                            {t.newComposition}
                        </Link>
                    }
                />
                <ListLacks ehrId={ehrId} leftOut={leftOut} />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.uid ?? `${row.name ?? ''}-${row.start ?? ''}`}
                    page={read ? { index: read.index, size: read.size, total: read.total } : firstPage}
                    sorting={[]}
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(narrowing, index, size)}
                    search={{
                        kind: 'submit',
                        value: term,
                        onChange: setTerm,
                        onSubmit: (value) => visit({ ...narrowing, q: value.trim() }),
                        placeholder: t.search,
                    }}
                    filters={
                        options.state === 'read' ? (
                            <>
                                <DataTableFacet
                                    title={t.template}
                                    options={facet(options.value.templates)}
                                    selected={narrowing.template}
                                    onChange={(template) => visit({ ...narrowing, template })}
                                    clearLabel={t.clear}
                                />
                                <DataTableFacet
                                    title={t.composer}
                                    options={choices(options.value.composers)}
                                    selected={pickedOf(narrowing)}
                                    onChange={(picked) => visit({ ...narrowing, ...askedOf(picked) })}
                                    clearLabel={t.clear}
                                />
                            </>
                        ) : null
                    }
                    rowActions={(row) =>
                        row.uid
                            ? [
                                  { id: 'open', label: t.open, href: compositionHref(ehrId, row.uid) },
                                  {
                                      id: 'versions',
                                      label: t.versions,
                                      href: `${compositionHref(ehrId, row.uid)}/versions`,
                                  },
                                  {
                                      id: 'copy',
                                      label: t.copyUid,
                                      onSelect: () => {
                                          const uid = row.uid ?? '';
                                          void navigator.clipboard.writeText(uid).then(() => toast(t.copied));
                                      },
                                  },
                              ]
                            : []
                    }
                    empty={
                        listing.state === 'read' ? (
                            <EmptyList record={record} none={narrowed ? t.noMatch : t.none} />
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                {options.state === 'failed' ? <FailureNote failure={options.failure} /> : null}
                {read && archivedSince(record) === null ? (
                    <p className="text-muted-foreground text-sm">
                        {counted(locale, read.total, t.count, number(read.total))}
                    </p>
                ) : null}
            </div>
        </>
    );
}

RecordCompositions.layout = (props: { record: Part<PatientRow>; ehrId: string }): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'compositions' },
    ],
});

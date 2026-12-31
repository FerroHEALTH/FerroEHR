// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    DataTable,
    DataTableFacet,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import { DraftNote } from '@/components/DraftNote';
import { FailureNote } from '@/components/FailureNote';
import { TemplateHeader } from '@/components/TemplateHeader';
import { RecordedTime } from '@/components/RecordedTime';
import { useViewerMessages } from '@/lang';
import { compositionHref, recordHref } from '@/lib/ehr';
import { useRecorded } from '@/lib/use-recorded';
import { counted, fill } from '@/lib/format';
import { templateHref } from '@/lib/template';
import { askedOf, pickedOf, useWriter } from '@/lib/writer';
import type { FrameProps } from '@/types/global';
import type { CompositionRow, NamedPatient, Part, TemplateRow } from '@/types/view';

/** One composition of the page (`views::template_compositions::Row`). */
type Row = Omit<CompositionRow, 'template'> & { ehrId: string };

/** The patient of a record on the page (`views::template_compositions::Person`). */
type Person = NamedPatient & { subjectLast: string | null };

/** The page's props (`views::template_compositions::TemplateCompositions`). */
type Props = {
    page: {
        id: string;
        header: Part<TemplateRow>;
        search: string;
        tooMany: boolean;
        days: number | null;
        composers: string[];
        patient: boolean;
        listing: Part<{ rows: Row[]; total: number; index: number; size: PageSize }>;
        patients: Part<Person[]>;
        options: Part<string[]>;
        today: number | null;
    };
};

/** What narrows the list, as the page posts it. */
type Narrowing = { q: string; days: number | null; composer: string[]; patient: boolean };

/** The periods the filter offers, in days back. */
const PERIODS = ['all', '7', '30', '365'];

/**
 * The compositions committed against a template, newest first, with the patient, composer, start
 * and version of each, narrowed by a patient search, a period and composers. A narrowing travels
 * in a POST body, so no name reaches an address.
 */
export default function TemplateCompositions({ page }: Readonly<Props>) {
    const { templateCompositions: t, nameUnknown } = useViewerMessages();
    const { number } = useFormat();
    const locale = useLocale();
    const [term, setTerm] = useState(page.search);
    const { listing, options, patients } = page;
    const read = listing.state === 'read' ? listing.value : null;
    const subjects = new Map(
        patients.state === 'read' ? patients.value.map((subject) => [subject.ehrId, subject] as const) : [],
    );
    const narrowing: Narrowing = {
        q: page.search,
        days: page.days,
        composer: page.composers,
        patient: page.patient,
    };
    const narrowed = page.search !== '' || page.days !== null || page.composers.length > 0 || page.patient;
    const { day: born } = useRecorded();
    const { writer, choices } = useWriter();

    const visit = (next: Narrowing, index = 0, size?: PageSize) => {
        const href = templateHref(page.id, 'compositions');
        if (next.q === '' && next.days === null && next.composer.length === 0 && !next.patient)
            router.get(href, size ? { page: index, size } : {});
        else router.post(href, { ...next, page: index, size });
    };

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => {
                const subject = subjects.get(row.original.ehrId);
                const facts = [
                    subject?.sex,
                    subject?.birthDate ? born(subject.birthDate) : null,
                    subject?.subjectLast ? `••••\u00a0${subject.subjectLast}` : null,
                ].filter(Boolean);
                const unnamed = subject?.nameUnknown ? nameUnknown[subject.nameUnknown].short : t.noCard;
                return (
                    <Link
                        href={recordHref(row.original.ehrId)}
                        className="flex min-h-6 flex-col justify-center leading-tight hover:underline"
                    >
                        <span className="font-medium">
                            {subject === undefined ? t.notNamed : (subject.name ?? unnamed)}
                        </span>
                        {facts.length > 0 ? (
                            <span className="text-muted-foreground text-xs">{facts.join(' · ')}</span>
                        ) : null}
                    </Link>
                );
            },
        },
        {
            id: 'composition',
            header: t.composition,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (
                <span className="flex flex-col items-start gap-1">
                    {row.original.uid ? (
                        <Link
                            href={compositionHref(row.original.ehrId, row.original.uid)}
                            className="decoration-border font-medium underline underline-offset-3 hover:decoration-current"
                        >
                            {row.original.name ?? t.unnamed}
                        </Link>
                    ) : (
                        <span>{row.original.name ?? t.unnamed}</span>
                    )}
                    <DraftNote draft={row.original.draft} />
                </span>
            ),
        },
        {
            id: 'start',
            header: t.start,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (row.original.start ? <RecordedTime at={row.original.start} /> : ''),
        },
        {
            id: 'composer',
            header: t.composer,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => writer(row.original.composer),
        },
        {
            id: 'version',
            header: t.version,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.version === null ? '' : <span className="tabular-nums">v{row.original.version}</span>,
        },
    ];
    const periods = PERIODS.map((value) => ({ value, label: t.periods[value] ?? value }));
    const empty =
        listing.state === 'failed' ? (
            <FailureNote failure={listing.failure} />
        ) : (
            <p className="text-muted-foreground text-sm">{page.tooMany ? t.tooMany : narrowed ? t.noMatch : t.none}</p>
        );
    return (
        <>
            <Head title={page.id} />
            <div className="flex flex-col gap-6">
                <TemplateHeader id={page.id} header={page.header} tab="compositions" />
                {patients.state === 'failed' ? <FailureNote failure={patients.failure} /> : null}
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.uid ?? `${row.ehrId}-${row.start ?? ''}`}
                    page={
                        read
                            ? { index: read.index, size: read.size, total: read.total }
                            : { index: 0, size: 25, total: 0 }
                    }
                    sorting={[]}
                    optionalColumns={['start', 'composer', 'version']}
                    hiddenColumns={[]}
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
                        <>
                            <Select
                                items={periods}
                                value={page.days === null ? 'all' : String(page.days)}
                                onValueChange={(value) =>
                                    visit({ ...narrowing, days: !value || value === 'all' ? null : Number(value) })
                                }
                            >
                                <SelectTrigger aria-label={t.period} size="sm">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {periods.map((period) => (
                                        <SelectItem key={period.value} value={period.value}>
                                            {period.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                            {options.state === 'read' ? (
                                <DataTableFacet
                                    title={t.composer}
                                    options={choices(options.value)}
                                    selected={pickedOf(narrowing)}
                                    onChange={(picked) => visit({ ...narrowing, ...askedOf(picked) })}
                                    clearLabel={t.clear}
                                />
                            ) : null}
                        </>
                    }
                    rowActions={(row) => [
                        ...(row.uid ? [{ id: 'open', label: t.open, href: compositionHref(row.ehrId, row.uid) }] : []),
                        { id: 'record', label: t.record, href: recordHref(row.ehrId) },
                    ]}
                    empty={empty}
                />
                {options.state === 'failed' ? <FailureNote failure={options.failure} /> : null}
                {read && !page.tooMany ? (
                    <p className="text-muted-foreground text-sm">
                        {[
                            counted(locale, read.total, t.count, number(read.total)),
                            page.today === null ? null : fill(t.today, { count: number(page.today) }),
                        ]
                            .filter(Boolean)
                            .join(', ')}
                    </p>
                ) : null}
                <p className="text-muted-foreground text-sm">{t.note}</p>
            </div>
        </>
    );
}

TemplateCompositions.layout = (props: Props): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'templates', href: '/templates' }, { title: props.page.id }],
});

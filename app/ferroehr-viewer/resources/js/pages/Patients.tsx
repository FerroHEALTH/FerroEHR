// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    DataTable,
    DataTableFacet,
    MaskedIdentifier,
    PageHeader,
    StatusBadge,
    type DataTableColumn,
    type PageSize,
    toast,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { PlusIcon, UploadIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { IdentifierCell } from '@/components/IdentifierCell';
import { OpenById } from '@/components/OpenById';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
import { useRecorded } from '@/lib/use-recorded';
import type { FrameProps } from '@/types/global';
import { copyEhrId, recordHref } from '@/lib/ehr';
import { revealSubject } from '@/lib/subject';
import type { Part, ListedPatient } from '@/types/view';

/** A page of the list (`views::patients::Listing`). */
type Listing = { rows: ListedPatient[]; total: number; index: number; size: PageSize };

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/** The filters the list keeps (`views::patients::Narrowing`). */
type Narrowing = { attention: boolean; recent: boolean; large: boolean; unarchived: boolean };

/** The page's props (`views::patients::Patients`). */
type Patients = {
    search: string;
    narrowing: Narrowing;
    /** Whether the CDR has no place to search a name or a date of birth in. */
    unsearchable: boolean;
    listing: Part<Listing>;
    now: string;
};

/**
 * The patient list: every EHR of the CDR newest first, each with its subject's name, date of birth
 * and sex, and a search by name, date of birth, subject id or EHR id that travels in a POST body.
 */
export default function PatientsPage({ patients }: Readonly<{ patients: Patients }>) {
    const { patients: t, nameUnknown } = useViewerMessages();
    const { administrator } = useReach();
    const { number, recent } = useFormat();
    const locale = useLocale();
    const { day } = useRecorded();
    const [term, setTerm] = useState(patients.search);
    const { listing, search, narrowing } = patients;
    const read = listing.state === 'read' ? listing.value : null;
    if (!administrator) return <OpenById asked={search} />;

    const visit = (q: string, page = 0, size?: PageSize, kept: Narrowing = narrowing) => {
        const narrowed = kept.attention || kept.recent || kept.large || kept.unarchived;
        if (q === '' && !narrowed) router.get('/patients', size ? { page, size } : {});
        else router.post('/patients', { q, page, size, ...kept });
    };
    const facet = (title: string, choices: { value: keyof Narrowing; label: string }[]) => (
        <DataTableFacet
            title={title}
            options={choices}
            selected={choices.filter(({ value }) => narrowing[value]).map(({ value }) => value)}
            onChange={(selected) =>
                visit(search, 0, read?.size, {
                    ...narrowing,
                    ...Object.fromEntries(choices.map(({ value }) => [value, selected.includes(value)])),
                })
            }
            clearLabel={t.clearFilter}
        />
    );
    const reveal = (ehrId: string) => async () => {
        const subject = await revealSubject(ehrId);
        if (subject === null) toast(t.revealRefused);
        return subject;
    };

    const columns: DataTableColumn<ListedPatient>[] = [
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => (
                <Link href={recordHref(row.original.ehrId)} className="font-medium hover:underline">
                    {row.original.name ?? (
                        <span className="text-muted-foreground">
                            {row.original.nameUnknown ? nameUnknown[row.original.nameUnknown].short : t.noCard}
                        </span>
                    )}
                </Link>
            ),
        },
        {
            id: 'born',
            header: t.born,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (row.original.birthDate ? day(row.original.birthDate) : ''),
        },
        {
            id: 'sex',
            header: t.sex,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => row.original.sex ?? '',
        },
        {
            id: 'subject',
            header: t.subject,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.subjectLast !== null ? (
                    <IdentifierCell namespace={row.original.namespace}>
                        <MaskedIdentifier
                            last={row.original.subjectLast}
                            label={fill(t.subjectLabel, { ehr: row.original.ehrId.slice(0, 8) })}
                            reveal={reveal(row.original.ehrId)}
                        />
                    </IdentifierCell>
                ) : (
                    ''
                ),
        },
        {
            id: 'ehr',
            header: t.ehrId,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => (
                <code className="font-mono text-sm" title={row.original.ehrId}>
                    {row.original.ehrId.slice(0, 8)}…
                </code>
            ),
        },
        {
            id: 'compositions',
            header: t.compositions,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{number(row.original.compositions)}</span>,
        },
        {
            id: 'lastCommit',
            header: t.lastCommit,
            meta: { phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => (row.original.lastCommitted ? recent(row.original.lastCommitted, patients.now) : ''),
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (
                <span className="inline-flex flex-wrap gap-1">
                    {row.original.archivedAt !== null ? <StatusBadge tone="warn">{t.archived}</StatusBadge> : null}
                    {row.original.personArchived ? <StatusBadge tone="warn">{t.personArchived}</StatusBadge> : null}
                    {row.original.queryable ? null : <StatusBadge tone="warn">{t.notQueryable}</StatusBadge>}
                    {row.original.modifiable ? null : <StatusBadge tone="warn">{t.notModifiable}</StatusBadge>}
                    {row.original.queryable && row.original.modifiable ? (
                        <StatusBadge tone="ok">{t.queryable}</StatusBadge>
                    ) : null}
                </span>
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
                    primary={
                        <Link href="/patients/new" className={buttonVariants()}>
                            <PlusIcon aria-hidden="true" />
                            {t.newEhr}
                        </Link>
                    }
                    secondary={
                        <Link href="/patients/import" className={buttonVariants({ variant: 'outline' })}>
                            <UploadIcon aria-hidden="true" />
                            {t.importExtract}
                        </Link>
                    }
                />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.ehrId}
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
                            {facet(t.status, [
                                { value: 'attention', label: t.needsAttention },
                                { value: 'unarchived', label: t.leaveOutArchived },
                            ])}
                            {facet(t.lastCommit, [{ value: 'recent', label: t.lastTwoDays }])}
                            {facet(t.compositions, [{ value: 'large', label: t.overHundred }])}
                        </>
                    }
                    optionalColumns={['born', 'sex', 'subject', 'ehr', 'compositions', 'lastCommit']}
                    hiddenColumns={[]}
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(search, index, size)}
                    rowActions={(row) => [
                        { id: 'open', label: t.open, href: recordHref(row.ehrId) },
                        { id: 'copy', label: t.copyEhrId, onSelect: () => copyEhrId(row.ehrId, t.copied) },
                    ]}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{search === '' ? t.none : t.noMatch}</p>
                        ) : search !== '' && listing.failure.status === 400 ? (
                            <p role="alert" className="text-sm">
                                {patients.unsearchable ? t.unsearchable : t.tooBroad}
                            </p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                {/* The line stands under every list and every search alike, so it says nothing of this one. */}
                <p className="text-muted-foreground text-sm">
                    {listing.state === 'read'
                        ? `${counted(locale, listing.value.total, t.count, number(listing.value.total))} · `
                        : null}
                    {t.restrictedLine}
                </p>
            </div>
        </>
    );
}

PatientsPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'patients' }] });

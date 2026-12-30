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
type Listing = {
    rows: ListedPatient[];
    total: number;
    /** Whether a search found more persons than the 50 whose records these are. */
    more: boolean;
    index: number;
    size: PageSize;
};

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/** The page's props (`views::patients::Patients`). */
type Patients = {
    search: string;
    /** Whether the list keeps only the records that take no change. */
    readOnly: boolean;
    listing: Part<Listing>;
};

/**
 * The patient list: the records AQL answers newest first, each with its subject's name, date of birth
 * and sex, and a search by name, date of birth, subject id or EHR id that travels in a POST body.
 */
export default function PatientsPage({ patients }: Readonly<{ patients: Patients }>) {
    const { patients: t, nameUnknown } = useViewerMessages();
    const { administrator } = useReach();
    const { moment, number } = useFormat();
    const locale = useLocale();
    const { day } = useRecorded();
    const [term, setTerm] = useState(patients.search);
    const { listing, search, readOnly } = patients;
    const read = listing.state === 'read' ? listing.value : null;
    if (!administrator) return <OpenById asked={search} />;

    const visit = (q: string, page = 0, size?: PageSize, kept = readOnly) => {
        if (q === '' && !kept) router.get('/patients', size ? { page, size } : {});
        else router.post('/patients', { q, page, size, read_only: kept });
    };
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
            id: 'created',
            header: t.created,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => (row.original.created ? moment(row.original.created) : ''),
        },
        {
            id: 'status',
            header: t.status,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (
                <span className="inline-flex flex-wrap gap-1">
                    {row.original.archivedAt !== null ? <StatusBadge tone="warn">{t.archived}</StatusBadge> : null}
                    {row.original.queryable ? null : <StatusBadge tone="warn">{t.notQueryable}</StatusBadge>}
                    {row.original.modifiable ? null : <StatusBadge tone="warn">{t.notModifiable}</StatusBadge>}
                    {row.original.archivedAt === null && row.original.queryable && row.original.modifiable ? (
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
                        <DataTableFacet
                            title={t.status}
                            options={[{ value: 'readOnly', label: t.notModifiable }]}
                            selected={readOnly ? ['readOnly'] : []}
                            onChange={(selected) => visit(search, 0, read?.size, selected.length > 0)}
                            clearLabel={t.clearFilter}
                        />
                    }
                    optionalColumns={['born', 'sex', 'subject', 'ehr', 'created']}
                    hiddenColumns={[]}
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(search, index, size)}
                    rowActions={(row) => [
                        { id: 'open', label: t.open, href: recordHref(row.ehrId) },
                        { id: 'copy', label: t.copyEhrId, onSelect: () => copyEhrId(row.ehrId, t.copied) },
                    ]}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">
                                {search === '' && !readOnly ? t.none : t.noMatch}
                            </p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                {/* The line stands under every list and every search alike, so it says nothing of this one. */}
                {read?.more ? (
                    <p role="status" className="text-sm">
                        {t.tooBroad}
                    </p>
                ) : null}
                <p className="text-muted-foreground text-sm">
                    {read && !read.more ? `${counted(locale, read.total, t.count, number(read.total))} · ` : null}
                    {t.restrictedLine}
                </p>
            </div>
        </>
    );
}

PatientsPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'patients' }] });

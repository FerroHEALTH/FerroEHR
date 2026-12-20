// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    DataTable,
    InputGroup,
    InputGroupAddon,
    InputGroupInput,
    LoggedNote,
    MaskedIdentifier,
    PageHeader,
    StatusBadge,
    type DataTableColumn,
    type PageSize,
    dateWriter,
    toast,
    useFormat,
    useLocale,
    utcDay,
} from '@ferrohealth/ui';
import { Head, Link, router, usePage } from '@inertiajs/react';
import { PlusIcon, SearchIcon, UploadIcon } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { csrfToken } from '@/lib/session';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One EHR of the page (`views::patients::Row`). */
type Row = {
    ehrId: string;
    name: string | null;
    birthDate: string | null;
    sex: string | null;
    subject: string | null;
    namespace: string | null;
    compositions: number;
    lastCommitted: string | null;
    queryable: boolean;
    modifiable: boolean;
};

/** A page of the list (`views::patients::Listing`). */
type Listing = { rows: Row[]; total: number; index: number; size: PageSize };

/** The page's props (`views::patients::Patients`). */
type Patients = { search: string; listing: Part<Listing> };

/** The whole subject id of `ehrId`, which the viewer reads from the EHR's status and the CDR logs. */
async function revealed(ehrId: string): Promise<string | null> {
    const answer = await fetch(`/patients/${ehrId}/subject`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
    });
    if (!answer.ok) return null;
    const body = (await answer.json()) as { subject: string | null };
    return body.subject;
}

/**
 * The patient list: every EHR of the CDR newest first, each with its subject's name, date of birth
 * and sex, and a search by name, date of birth, subject id or EHR id that travels in a POST body.
 */
export default function PatientsPage({ patients }: Readonly<{ patients: Patients }>) {
    const t = useViewerMessages().patients;
    const { number, moment } = useFormat();
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A date of birth is a calendar day, so it is written in no time zone of its own.
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    const [term, setTerm] = useState(patients.search);
    const { listing, search } = patients;

    const visit = (q: string, page = 0, size?: PageSize) => {
        if (q === '') router.get('/patients', size ? { page, size } : {});
        else router.post('/patients', { q, page, size });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        visit(term.trim());
    };
    const reveal = (ehrId: string) => async () => {
        const subject = await revealed(ehrId);
        if (subject === null) toast(t.revealRefused);
        return subject;
    };

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => row.original.name ?? <span className="text-muted-foreground">{t.noCard}</span>,
        },
        {
            id: 'born',
            header: t.born,
            enableSorting: false,
            cell: ({ row }) => (row.original.birthDate ? day.date(utcDay(row.original.birthDate)) : ''),
        },
        { id: 'sex', header: t.sex, enableSorting: false, cell: ({ row }) => row.original.sex ?? '' },
        {
            id: 'subject',
            header: t.subject,
            enableSorting: false,
            cell: ({ row }) =>
                row.original.subject ? (
                    <span className="inline-flex flex-wrap items-center gap-1">
                        {row.original.namespace ? (
                            <span className="text-muted-foreground">{row.original.namespace} /</span>
                        ) : null}
                        <MaskedIdentifier
                            masked={row.original.subject.replace(/^\*+/, '•••• ')}
                            label={fill(t.subjectLabel, { ehr: row.original.ehrId.slice(0, 8) })}
                            reveal={reveal(row.original.ehrId)}
                        />
                    </span>
                ) : (
                    ''
                ),
        },
        {
            id: 'ehr',
            header: t.ehrId,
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
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{number(row.original.compositions)}</span>,
        },
        {
            id: 'lastCommit',
            header: t.lastCommit,
            enableSorting: false,
            cell: ({ row }) => (row.original.lastCommitted ? moment(row.original.lastCommitted) : ''),
        },
        {
            id: 'status',
            header: t.status,
            enableSorting: false,
            cell: ({ row }) =>
                !row.original.queryable ? (
                    <StatusBadge tone="warn">{t.notQueryable}</StatusBadge>
                ) : !row.original.modifiable ? (
                    <StatusBadge tone="warn">{t.notModifiable}</StatusBadge>
                ) : (
                    <StatusBadge tone="ok">{t.queryable}</StatusBadge>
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
                <form
                    role="search"
                    aria-label={t.title}
                    onSubmit={submit}
                    className="flex flex-wrap items-center gap-2"
                >
                    <InputGroup className="h-9 w-full sm:w-96">
                        <InputGroupInput
                            type="search"
                            name="q"
                            aria-label={t.search}
                            placeholder={t.search}
                            value={term}
                            onChange={(event) => setTerm(event.target.value)}
                        />
                        <InputGroupAddon>
                            <SearchIcon aria-hidden="true" />
                        </InputGroupAddon>
                    </InputGroup>
                    <Button type="submit">{t.searchButton}</Button>
                    {search === '' ? null : (
                        <Button
                            type="button"
                            variant="ghost"
                            onClick={() => {
                                setTerm('');
                                visit('');
                            }}
                        >
                            {t.clear}
                        </Button>
                    )}
                    <LoggedNote className="sm:ml-auto" />
                </form>
                {listing.state === 'read' ? (
                    <DataTable
                        caption={t.caption}
                        columns={columns}
                        rows={listing.value.rows}
                        rowId={(row) => row.ehrId}
                        page={{ index: listing.value.index, size: listing.value.size, total: listing.value.total }}
                        sorting={[]}
                        onSortingChange={() => undefined}
                        onPageChange={({ index, size }) => visit(search, index, size)}
                        empty={<p className="text-muted-foreground text-sm">{search === '' ? t.none : t.noMatch}</p>}
                    />
                ) : search !== '' && listing.failure.status === 400 ? (
                    <p role="alert" className="text-sm">
                        {t.tooBroad}
                    </p>
                ) : (
                    <FailureNote failure={listing.failure} />
                )}
                {listing.state === 'read' ? (
                    <p className="text-muted-foreground text-sm">
                        {counted(locale, listing.value.total, t.count, number(listing.value.total))}
                    </p>
                ) : null}
            </div>
        </>
    );
}

PatientsPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'patients' }] });

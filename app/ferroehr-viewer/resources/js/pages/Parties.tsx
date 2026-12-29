// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    DataTable,
    DataTableFacet,
    MaskedIdentifier,
    PageHeader,
    type DataTableColumn,
    type PageSize,
    toast,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { PlusIcon } from 'lucide-react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { IdentifierCell } from '@/components/IdentifierCell';
import { PartyName, usePartyWords } from '@/components/PartyName';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { partyHref, revealIdentifier } from '@/lib/party';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { ListedParty, Part } from '@/types/view';

/** A page of the list (`views::party_list::Listing`). */
type Listing = {
    rows: ListedParty[];
    total: number;
    index: number;
    size: PageSize;
    /** How many relationships are stored on their own with a party at either end, by its id. */
    apart: Part<Partial<Record<string, number>>>;
};

/** The page's props (`views::party_list::Parties`). */
type Parties = {
    search: string;
    kind: ListedParty['kind'] | null;
    listing: Part<Listing>;
};

/** The kinds the Kind filter offers, in the order of the RM demographic package. */
const KINDS = ['PERSON', 'ORGANISATION', 'GROUP', 'ROLE', 'AGENT'] as const;

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/**
 * The party list: every party the user may read, newest first, each with what tells it from the next, searched
 * by name or identifier in a POST body.
 */
export default function PartiesPage({ parties }: Readonly<{ parties: Parties }>) {
    const t = useViewerMessages().parties;
    const reach = useReach();
    const { number } = useFormat();
    const locale = useLocale();
    const [term, setTerm] = useState(parties.search);
    const words = usePartyWords();
    const { listing, search, kind } = parties;
    const read = listing.state === 'read' ? listing.value : null;

    const visit = (q: string, page = 0, size?: PageSize, kept = kind) => {
        if (q === '' && kept === null) router.get('/parties', size ? { page, size } : {});
        else router.post('/parties', { q, page, size, kind: kept ?? undefined });
    };
    const reveal = (uid: string) => async () => {
        const identifier = await revealIdentifier(uid);
        if (identifier === null) toast(t.revealRefused);
        return identifier;
    };

    const columns: DataTableColumn<ListedParty>[] = [
        {
            id: 'party',
            header: t.party,
            enableSorting: false,
            cell: ({ row }) => <PartyName party={row.original} />,
        },
        {
            id: 'kind',
            header: t.kind,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) =>
                row.original.grants.length > 0 ? t.grant : (t.kinds[row.original.kind] ?? row.original.kind),
        },
        {
            id: 'identifier',
            header: t.identifier,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => {
                const { identifier, uid, name } = row.original;
                if (identifier === null) return '';
                return (
                    <IdentifierCell namespace={identifier.issuer}>
                        {identifier.last !== null ? (
                            <MaskedIdentifier
                                last={identifier.last}
                                label={fill(t.identifierLabel, { name: name ?? t.unnamed })}
                                reveal={reveal(uid)}
                            />
                        ) : (
                            <code className="font-mono text-sm">{identifier.id}</code>
                        )}
                    </IdentifierCell>
                );
            },
        },
        {
            id: 'roles',
            header: t.roles,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => row.original.roles.map(words).join(', '),
        },
        {
            id: 'relationships',
            header: t.relationships,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row: { original } }) =>
                read?.apart.state === 'read' ? (
                    <span className="tabular-nums">
                        {number(original.relationships + (read.apart.value[original.uid] ?? 0))}
                    </span>
                ) : null,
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
                        reach.parties ? (
                            <Link href="/parties/new" className={buttonVariants()}>
                                <PlusIcon aria-hidden="true" />
                                {t.newParty}
                            </Link>
                        ) : undefined
                    }
                />
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.uid}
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
                            title={t.kind}
                            options={KINDS.map((value) => ({
                                value,
                                label: t.kinds[value] ?? value,
                            }))}
                            selected={kind ? [kind] : []}
                            onChange={(selected) => {
                                // The CDR keeps one kind, so the newest choice replaces the last.
                                const chosen = KINDS.find((value) => value !== kind && selected.includes(value));
                                visit(search, 0, read?.size, chosen ?? null);
                            }}
                            clearLabel={t.clearFilter}
                        />
                    }
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit(search, index, size)}
                    rowActions={(row) => [{ id: 'open', label: t.open, href: partyHref(row.uid) }]}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{search === '' ? t.none : t.noMatch}</p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                {read?.apart.state === 'failed' ? (
                    <p role="alert" className="text-sm">
                        {fill(t.relationshipsFailed, { status: read.apart.failure.status ?? '' })}
                    </p>
                ) : null}
                {read ? (
                    <p className="text-muted-foreground text-sm">
                        {counted(locale, read.total, t.count, number(read.total))}. {t.relationshipsLine}
                    </p>
                ) : null}
            </div>
        </>
    );
}

PartiesPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'parties' }] });

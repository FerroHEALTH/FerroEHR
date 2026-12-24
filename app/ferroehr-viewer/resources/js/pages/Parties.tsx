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
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { partyHref, revealIdentifier } from '@/lib/party';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { Failure, Part, PartyRow } from '@/types/view';

/** A page of the list (`views::parties::Listing`). */
type Listing = { rows: PartyRow[]; total: number; index: number; size: PageSize; roles: Failure | null };

/** The page's props (`views::parties::Parties`). */
type Parties = { search: string; kind: PartyRow['kind']; related: boolean; listing: Part<Listing> };

/** The kinds the Kind filter offers, in the order of the RM demographic package. */
const KINDS = ['PERSON', 'ORGANISATION', 'GROUP', 'ROLE', 'AGENT'] as const;

/** The page a failed read draws its table at. */
const firstPage = { index: 0, size: 25 as PageSize, total: 0 };

/**
 * The party list: every party of the CDR's demographic store, newest first, with its name, kind,
 * identifier, roles and relationships, searched by name or identifier in a POST body.
 */
export default function PartiesPage({ parties }: Readonly<{ parties: Parties }>) {
    const t = useViewerMessages().parties;
    const reach = useReach();
    const { number } = useFormat();
    const locale = useLocale();
    const [term, setTerm] = useState(parties.search);
    const { listing, search, kind, related } = parties;
    const read = listing.state === 'read' ? listing.value : null;

    const visit = (q: string, page = 0, size?: PageSize, kept = { kind, related }) => {
        if (q === '' && kept.kind === null && !kept.related) router.get('/parties', size ? { page, size } : {});
        else router.post('/parties', { q, page, size, kind: kept.kind ?? undefined, related: kept.related });
    };
    const reveal = (uid: string) => async () => {
        const identifier = await revealIdentifier(uid);
        if (identifier === null) toast(t.revealRefused);
        return identifier;
    };

    const columns: DataTableColumn<PartyRow>[] = [
        {
            id: 'party',
            header: t.party,
            enableSorting: false,
            cell: ({ row }) => (
                <Link href={partyHref(row.original.uid)} className="font-medium hover:underline">
                    {row.original.name ?? <span className="text-muted-foreground">{t.unnamed}</span>}
                </Link>
            ),
        },
        {
            id: 'kind',
            header: t.kind,
            meta: { oneLine: true, phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => (row.original.kind ? (t.kinds[row.original.kind] ?? row.original.kind) : ''),
        },
        {
            id: 'identifier',
            header: t.identifier,
            meta: { phone: 'under' },
            enableSorting: false,
            cell: ({ row }) => {
                const { issuer, identifier, identifierLast, uid, name } = row.original;
                if (identifier === null && identifierLast === null) return '';
                return (
                    <IdentifierCell namespace={issuer}>
                        {identifierLast !== null ? (
                            <MaskedIdentifier
                                last={identifierLast}
                                label={fill(t.identifierLabel, { name: name ?? t.unnamed })}
                                reveal={reveal(uid)}
                            />
                        ) : (
                            <code className="font-mono text-sm">{identifier}</code>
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
            cell: ({ row }) => row.original.roles.join(', '),
        },
        {
            id: 'relationships',
            header: t.relationships,
            meta: { oneLine: true, phone: 'hide' },
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{number(row.original.relationships)}</span>,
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
                        <>
                            <DataTableFacet
                                title={t.kind}
                                options={KINDS.map((value) => ({ value, label: t.kinds[value] ?? value }))}
                                selected={kind ? [kind] : []}
                                onChange={(selected) => {
                                    // One kind roots the query at its class, so the newest choice replaces the last.
                                    const chosen = selected.find((value) => value !== kind) ?? null;
                                    visit(search, 0, read?.size, { kind: chosen as PartyRow['kind'], related });
                                }}
                                clearLabel={t.clearFilter}
                            />
                            <DataTableFacet
                                title={t.related}
                                options={[{ value: 'related', label: t.relatedOption }]}
                                selected={related ? ['related'] : []}
                                onChange={(selected) =>
                                    visit(search, 0, read?.size, { kind, related: selected.includes('related') })
                                }
                                clearLabel={t.clearFilter}
                            />
                        </>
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
                {read?.roles ? (
                    <p role="alert" className="text-sm">
                        {fill(t.rolesFailed, { status: read.roles.status ?? '' })}
                    </p>
                ) : null}
                {read ? (
                    <p className="text-muted-foreground text-sm">
                        {counted(locale, read.total, t.count, number(read.total))}
                    </p>
                ) : null}
            </div>
        </>
    );
}

PartiesPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'parties' }] });

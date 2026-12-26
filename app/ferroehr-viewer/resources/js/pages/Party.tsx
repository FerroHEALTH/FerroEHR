// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DataTable,
    DefinitionList,
    LoggedNote,
    MaskedIdentifier,
    PageTabs,
    StatusBadge,
    buttonVariants,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    toast,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { PencilIcon } from 'lucide-react';
import { useState, type ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { PageHeader } from '@/components/PageHeader';
import { Holder, usePartyWords } from '@/components/PartyName';
import { RefusalAlert } from '@/components/RefusalAlert';
import { RekeyPerson } from '@/components/RekeyPerson';
import { useViewerMessages } from '@/lang';
import { useCommitter } from '@/lib/committer';
import { RelationshipActions } from '@/components/RelationshipActions';
import { fill, initials } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';
import { grantHref, membershipHref, partyHref, revealIdentifier } from '@/lib/party';
import type { FrameProps } from '@/types/global';
import type { NamedParty, Part, Revision } from '@/types/view';

/** What every tab shows above it (`views::party::Header`). */
type Header = NamedParty & {
    /** Who performs a role; null when the user may not read that party. */
    performer: NamedParty | null;
    version: number | null;
};

/** One relationship (`views::party::Relationship`). */
type Relationship = {
    other: string;
    otherName: string | null;
    name: string;
    /** The code of its name in the access terminology, whose words the page has. */
    code: string | null;
    direction: 'outgoing' | 'incoming';
    from: string | null;
    to: string | null;
    /** The id of a person's membership, which has a page of its own. */
    membership: string | null;
};

/** A page of them (`views::party::RelationshipList`). */
type RelationshipList = { rows: Relationship[]; index: number; size: PageSize; more: boolean };

/** A labelled value (`views::party::Line`). */
type Line = { label: string; value: string };

/** One identifier (`views::party::IdentifierRow`). */
type IdentifierRow = {
    kind: string | null;
    id: string | null;
    last: string | null;
    issuer: string | null;
    assigner: string | null;
};

/** The Details tab (`views::party::Details`). */
type Details = {
    values: Line[];
    identifiers: IdentifierRow[];
    contacts: Line[];
    languages: string[];
    versions: Part<Revision[]>;
};

/** The page's props (`views::party::PartyPage`). */
type PartyProps = {
    tab: 'relationships' | 'details';
    header: Part<Header>;
    relationships: Part<RelationshipList> | null;
    details: Details | null;
};

/** A column: its title, whether it holds short values on one line, and whether a phone writes it under the first cell. */
type Column = { title: string; oneLine?: boolean; under?: boolean };

/** A table of `head` over `rows`, the shape every list of this page takes. */
function Rows({ caption, head, rows }: Readonly<{ caption: string; head: Column[]; rows: ReactNode[][] }>) {
    return (
        <Table>
            <TableCaption className="sr-only">{caption}</TableCaption>
            <TableHeader>
                <TableRow>
                    {head.map(({ title, under }) => (
                        <TableHead key={title} phone={under ? 'under' : undefined}>
                            {title}
                        </TableHead>
                    ))}
                </TableRow>
            </TableHeader>
            <TableBody>
                {rows.map((cells, row) => (
                    // The rows are drawn once from the server's order and never reordered.
                    <TableRow key={row}>
                        {cells.map((cell, column) => (
                            <TableCell
                                key={column}
                                oneLine={head[column]?.oneLine}
                                phone={head[column]?.under ? 'under' : undefined}
                                under={
                                    column === 0
                                        ? head.flatMap((other, at) =>
                                              other.under ? [{ label: other.title, value: cells[at] }] : [],
                                          )
                                        : undefined
                                }
                            >
                                {cell}
                            </TableCell>
                        ))}
                    </TableRow>
                ))}
            </TableBody>
        </Table>
    );
}

/** The period of a relationship: its first and last days, or "open" while it holds. */
function usePeriod() {
    const t = useViewerMessages().party;
    const { day: written } = useRecorded();
    return (from: string | null, to: string | null) =>
        fill(t.periodRange, { from: from ? written(from) : t.unknown, to: to ? written(to) : t.open });
}

/** The Relationships tab: a page of the party's own relationships, of those of others that point to it and of those stored on their own. */
function Relationships({ uid, part }: Readonly<{ uid: string; part: Part<RelationshipList> }>) {
    const t = useViewerMessages().party;
    const period = usePeriod();
    if (part.state === 'failed') return <FailureNote failure={part.failure} />;
    const { rows, index, size, more } = part.value;
    const columns: DataTableColumn<Relationship & { at: number }>[] = [
        {
            id: 'other',
            header: t.otherParty,
            cell: ({ row }) => (
                <Link
                    href={partyHref(row.original.other)}
                    className="decoration-border font-medium underline underline-offset-3 hover:decoration-current"
                >
                    {row.original.otherName ?? t.unnamed}
                </Link>
            ),
        },
        {
            id: 'relationship',
            header: t.relationship,
            cell: ({ row: { original } }) => {
                const name = (original.code === null ? undefined : t.relationshipCodes[original.code]) ?? original.name;
                return original.membership === null ? (
                    name
                ) : (
                    <Link
                        href={membershipHref(original.membership)}
                        className="decoration-border underline underline-offset-3 hover:decoration-current"
                    >
                        {name}
                    </Link>
                );
            },
        },
        {
            id: 'direction',
            header: t.direction,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => (row.original.direction === 'outgoing' ? t.outgoing : t.incoming),
        },
        {
            id: 'period',
            header: t.period,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => period(row.original.from, row.original.to),
        },
    ];
    return (
        <DataTable
            caption={t.relationships}
            columns={columns}
            rows={rows.map((row, at) => ({ ...row, at }))}
            rowId={(row) => `${row.at}`}
            page={{ index, size, more }}
            sorting={[]}
            onSortingChange={() => undefined}
            onPageChange={(next) => router.get(partyHref(uid, 'relationships'), { page: next.index, size: next.size })}
            empty={
                <p className="text-muted-foreground text-sm">
                    {index === 0 ? t.noRelationships : t.noMoreRelationships}
                </p>
            }
        />
    );
}

/** The Details tab: the values, identifiers, contacts, languages and versions. */
function DetailsTab({ details }: Readonly<{ details: Details }>) {
    const t = useViewerMessages().party;
    const { moment } = useFormat();
    const committerOf = useCommitter();
    const lines = [
        ...details.values,
        ...details.contacts,
        ...(details.languages.length > 0 ? [{ label: t.languages, value: details.languages.join(', ') }] : []),
    ];
    return (
        <div className="grid gap-6 lg:grid-cols-2">
            <Card>
                <CardHeader>
                    <CardTitle>{t.details}</CardTitle>
                </CardHeader>
                <CardContent>
                    {lines.length === 0 ? (
                        <p className="text-muted-foreground text-sm">{t.noDetails}</p>
                    ) : (
                        <DefinitionList
                            items={lines.map((line, index) => ({
                                id: `${index}`,
                                label: line.label,
                                value: line.value,
                            }))}
                        />
                    )}
                </CardContent>
            </Card>
            <div className="flex flex-col gap-6">
                <Card>
                    <CardHeader>
                        <CardTitle>{t.identifiers}</CardTitle>
                    </CardHeader>
                    <CardContent>
                        {details.identifiers.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.noIdentifiers}</p>
                        ) : (
                            <Rows
                                caption={t.identifiers}
                                head={[{ title: t.type }, { title: t.id }, { title: t.issuer }]}
                                rows={details.identifiers.map((row) => [
                                    row.kind ?? '',
                                    row.last !== null ? (
                                        <span className="font-mono">{`•••• ${row.last}`}</span>
                                    ) : (
                                        <code className="font-mono">{row.id}</code>
                                    ),
                                    row.issuer ?? row.assigner ?? '',
                                ])}
                            />
                        )}
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.versions}</CardTitle>
                    </CardHeader>
                    <CardContent className="flex flex-col gap-3">
                        {details.versions.state === 'failed' ? (
                            <FailureNote failure={details.versions.failure} />
                        ) : (
                            <Rows
                                caption={t.versions}
                                head={[
                                    { title: t.version, oneLine: true },
                                    { title: t.saved, oneLine: true },
                                    { title: t.by },
                                ]}
                                rows={details.versions.value.map((revision) => [
                                    revision.number === null ? '' : `v${revision.number}`,
                                    revision.commit ? moment(revision.commit.committed) : '',
                                    revision.commit ? committerOf(revision.commit) : '',
                                ])}
                            />
                        )}
                        <p className="text-muted-foreground text-sm">{t.versionsNote}</p>
                    </CardContent>
                </Card>
            </div>
        </div>
    );
}

/** The header every tab shares: what the party is called, its type or whose role it is, what identifies it, its kind and version. */
function PartyHeader({ header, tab }: Readonly<{ header: Header; tab: PartyProps['tab'] }>) {
    const t = useViewerMessages().party;
    const { kinds, grant, archived, scopes } = useViewerMessages().parties;
    const words = usePartyWords();
    // The refusal of a move alone: a dialog of the page draws its own, and the page's errors hold either.
    const [refused, setRefused] = useState<string>();
    const [moving, setMoving] = useState<'archive' | 'restore' | null>(null);
    const [rekeying, setRekeying] = useState(false);
    const [processing, setProcessing] = useState(false);
    const move = () => {
        if (!moving) return;
        router.post(
            partyHref(header.uid, 'archive'),
            { way: moving },
            {
                onStart: () => {
                    setProcessing(true);
                    setRefused(undefined);
                },
                onError: (errors) => setRefused(errors.cdr),
                onFinish: () => {
                    setProcessing(false);
                    setMoving(null);
                },
            },
        );
    };
    const reveal = async () => {
        const identifier = await revealIdentifier(header.uid);
        if (identifier === null) toast(t.revealRefused);
        return identifier;
    };
    const { identifier } = header;
    const lines: { id: string; line: ReactNode }[] = [
        ...(header.kind === 'ROLE'
            ? [{ id: 'holder', line: <Holder performer={header.performer} /> }]
            : header.type
              ? [{ id: 'type', line: header.type }]
              : []),
        ...(identifier
            ? [
                  {
                      id: 'identifier',
                      line: (
                          <span className="inline-flex flex-wrap items-center gap-1">
                              {identifier.issuer ? <span>{identifier.issuer} /</span> : null}
                              {identifier.last !== null ? (
                                  <MaskedIdentifier
                                      last={identifier.last}
                                      label={fill(t.identifierLabel, { name: header.name ?? t.unnamed })}
                                      reveal={reveal}
                                  />
                              ) : (
                                  <code className="font-mono">{identifier.id}</code>
                              )}
                          </span>
                      ),
                  },
              ]
            : []),
        ...(header.version !== null ? [{ id: 'version', line: fill(t.versionLine, { version: header.version }) }] : []),
        ...(header.grants.length > 0
            ? [
                  {
                      id: 'scopes',
                      line: (
                          <Link href={grantHref(header.uid)} className="underline underline-offset-3">
                              {scopes}
                          </Link>
                      ),
                  },
              ]
            : []),
    ];
    const description = (
        <span className="text-muted-foreground inline-flex flex-wrap items-center gap-x-1.5 gap-y-1">
            {lines.map(({ id, line }, at) => (
                // The dot stays with the part before it, so no line begins with one.
                <span key={id}>
                    <span>{line}</span>
                    {at < lines.length - 1 ? <span>{'\u00a0·'}</span> : null}
                </span>
            ))}
        </span>
    );
    return (
        <div className="flex flex-col gap-4">
            <RefusalAlert code={refused} />
            <PageHeader
                title={words(header)}
                avatar={header.kind === 'PERSON' ? initials(header.name) : undefined}
                description={description}
                primary={
                    // The Relationships tab has a main action of its own.
                    <Link
                        href={partyHref(header.uid, 'edit')}
                        className={buttonVariants({ variant: tab === 'relationships' ? 'outline' : 'default' })}
                    >
                        <PencilIcon aria-hidden="true" />
                        {t.edit}
                    </Link>
                }
                more={[
                    ...(header.kind === 'PERSON'
                        ? [{ id: 'rekey', label: t.rekey, onSelect: () => setRekeying(true) }]
                        : []),
                    { id: 'archive', label: t.archive, onSelect: () => setMoving('archive') },
                    { id: 'restore', label: t.restore, onSelect: () => setMoving('restore') },
                ]}
            >
                <div className="flex flex-wrap items-center gap-2">
                    <StatusBadge tone="neutral">
                        {header.grants.length > 0 ? grant : (kinds[header.kind] ?? header.kind)}
                    </StatusBadge>
                    {header.archived ? <StatusBadge tone="warn">{archived}</StatusBadge> : null}
                </div>
            </PageHeader>
            <ConfirmDialog
                open={moving !== null}
                onOpenChange={(open) => !open && setMoving(null)}
                title={moving === 'restore' ? t.restoreTitle : t.archiveTitle}
                description={moving === 'restore' ? t.restoreLine : t.archiveLine}
                confirmLabel={moving === 'restore' ? t.restoreConfirm : t.archiveConfirm}
                onConfirm={move}
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.adminRole}</p>
            </ConfirmDialog>
            {header.kind === 'PERSON' ? (
                <RekeyPerson uid={header.uid} open={rekeying} onOpenChange={setRekeying} />
            ) : null}
        </div>
    );
}

/** A party of the demographic store: its header, and its relationships or its details. */
export default function PartyPage({ party }: Readonly<{ party: PartyProps }>) {
    const t = useViewerMessages().party;
    const words = usePartyWords();
    if (party.header.state === 'failed') {
        return (
            <>
                <Head title={t.title} />
                <FailureNote failure={party.header.failure} />
            </>
        );
    }
    const header = party.header.value;
    return (
        <>
            <Head title={words(header)} />
            <div className="flex flex-col gap-6">
                <PartyHeader header={header} tab={party.tab} />
                <PageTabs
                    label={t.views}
                    tabs={[
                        // A relationship can name a patient, so a party opens on its details.
                        {
                            title: t.details,
                            href: partyHref(header.uid),
                            isActive: party.tab === 'details',
                        },
                        {
                            title: t.relationships,
                            href: partyHref(header.uid, 'relationships'),
                            isActive: party.tab === 'relationships',
                        },
                    ]}
                />
                {party.relationships ? (
                    <>
                        <RelationshipActions header={header} />
                        <Relationships uid={header.uid} part={party.relationships} />
                    </>
                ) : null}
                {party.details ? <DetailsTab details={party.details} /> : null}
                <LoggedNote>{t.logged}</LoggedNote>
            </div>
        </>
    );
}

PartyPage.layout = (props: { party: PartyProps }): FrameProps => ({
    crumbs: [
        { nav: 'parties', href: '/parties' },
        props.party.header.state === 'read' &&
        props.party.header.value.name &&
        props.party.header.value.grants.length === 0
            ? { title: props.party.header.value.name }
            : { nav: 'party' },
    ],
});

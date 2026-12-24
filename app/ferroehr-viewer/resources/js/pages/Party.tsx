// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DataTable,
    DefinitionList,
    LoggedNote,
    MaskedIdentifier,
    PageHeader,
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
import { PencilIcon, PlusIcon } from 'lucide-react';
import { type ReactNode, useState } from 'react';

import { AddMembership } from '@/components/AddMembership';
import { AddRelationship } from '@/components/AddRelationship';
import type { OfferedRoles } from '@/components/CareRoleField';
import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { RekeyPerson } from '@/components/RekeyPerson';
import { useViewerMessages } from '@/lang';
import { readCareRoles } from '@/lib/care';
import { fill, initials } from '@/lib/format';
import { membershipHref, partyHref, revealIdentifier } from '@/lib/party';
import { useRecorded } from '@/lib/use-recorded';
import type { FrameProps } from '@/types/global';
import type { Part, PartyRow, Revision } from '@/types/view';

/** What every tab shows above it (`views::party::Header`). */
type Header = {
    uid: string;
    name: string | null;
    kind: NonNullable<PartyRow['kind']>;
    issuer: string | null;
    identifier: string | null;
    identifierLast: string | null;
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
function DetailsTab({ details, person }: Readonly<{ details: Details; person: boolean }>) {
    const t = useViewerMessages().party;
    const { moment } = useFormat();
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
                                    person ? (
                                        <span className="font-mono">{`•••• ${row.last ?? ''}`}</span>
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
                                    revision.commit?.committer ?? '',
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

/** The kinds the viewer archives; the server refuses any other. */
const ARCHIVED_KINDS = ['ORGANISATION', 'GROUP', 'AGENT'];

/** The header every tab shares: name, kind, identifier with Reveal for a person, and version. */
function PartyHeader({ header, tab }: Readonly<{ header: Header; tab: PartyProps['tab'] }>) {
    const t = useViewerMessages().party;
    const kinds = useViewerMessages().parties.kinds;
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
    const identified = header.identifier !== null || header.identifierLast !== null;
    const description = (
        <span className="text-muted-foreground inline-flex flex-wrap items-center gap-x-1.5 gap-y-1">
            {identified ? (
                <span className="inline-flex flex-wrap items-center gap-1">
                    {header.issuer ? <span>{header.issuer} /</span> : null}
                    {header.identifierLast !== null ? (
                        <MaskedIdentifier
                            last={header.identifierLast}
                            label={fill(t.identifierLabel, { name: header.name ?? t.unnamed })}
                            reveal={reveal}
                        />
                    ) : (
                        <code className="font-mono">{header.identifier}</code>
                    )}
                </span>
            ) : null}
            {identified && header.version !== null ? <span>·</span> : null}
            {header.version !== null ? <span>{fill(t.versionLine, { version: header.version })}</span> : null}
        </span>
    );
    return (
        <div className="flex flex-col gap-4">
            <RefusalAlert code={refused} />
            <PageHeader
                title={header.name ?? t.unnamed}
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
                    ...(ARCHIVED_KINDS.includes(header.kind)
                        ? [{ id: 'archive', label: t.archive, onSelect: () => setMoving('archive') }]
                        : []),
                    { id: 'restore', label: t.restore, onSelect: () => setMoving('restore') },
                ]}
            >
                <div className="flex flex-wrap items-center gap-2">
                    <StatusBadge tone="neutral">{kinds[header.kind] ?? header.kind}</StatusBadge>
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

/** What the Relationships tab adds to the party. */
function RelationshipActions({ header }: Readonly<{ header: Header }>) {
    const t = useViewerMessages().party;
    const words = useViewerMessages().membership;
    const [adding, setAdding] = useState<'relationship' | 'membership' | null>(null);
    const [offered, setOffered] = useState<OfferedRoles>(null);
    const name = header.name ?? t.unnamed;
    // A membership joins a person to a care team or a unit, so no other kind of party takes one.
    const joins = ['PERSON', 'GROUP', 'ORGANISATION'].includes(header.kind);
    const enrol = () => {
        setAdding('membership');
        if (offered === null || offered.failure) void readCareRoles().then(setOffered);
    };
    return (
        <div className="flex flex-wrap justify-end gap-2">
            <Button variant={joins ? 'outline' : 'default'} onClick={() => setAdding('relationship')}>
                <PlusIcon aria-hidden="true" />
                {t.add.title}
            </Button>
            {joins ? (
                <Button onClick={enrol}>
                    <PlusIcon aria-hidden="true" />
                    {words.add}
                </Button>
            ) : null}
            <AddRelationship
                uid={header.uid}
                name={name}
                open={adding === 'relationship'}
                onOpenChange={(open) => setAdding(open ? 'relationship' : null)}
            />
            <AddMembership
                uid={header.uid}
                name={name}
                person={header.kind === 'PERSON'}
                offered={offered}
                open={adding === 'membership'}
                onOpenChange={(open) => setAdding(open ? 'membership' : null)}
            />
        </div>
    );
}

/** A party of the demographic store: its header, and its relationships or its details. */
export default function PartyPage({ party }: Readonly<{ party: PartyProps }>) {
    const t = useViewerMessages().party;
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
            <Head title={header.name ?? t.unnamed} />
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
                {party.details ? <DetailsTab details={party.details} person={header.kind === 'PERSON'} /> : null}
                <LoggedNote>{t.logged}</LoggedNote>
            </div>
        </>
    );
}

PartyPage.layout = (props: { party: PartyProps }): FrameProps => ({
    crumbs: [
        { nav: 'parties', href: '/parties' },
        props.party.header.state === 'read' && props.party.header.value.name
            ? { title: props.party.header.value.name }
            : { nav: 'party' },
    ],
});

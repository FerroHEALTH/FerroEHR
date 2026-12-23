// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    DataTable,
    MaskedIdentifier,
    toast,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Link, router } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { partyHref, revealIdentifier } from '@/lib/party';
import type { Part, PartyRow } from '@/types/view';

/** One care relationship that reaches the party (`views::party_care::Row`). */
type CareRow = {
    patient: string;
    name: string | null;
    identifierLast: string | null;
    role: { text: string; code: string | null } | null;
    from: string | null;
    team: { uid: string; name: string | null; members: number } | null;
};

/** A page of them (`views::party_care::CareList`). */
export type CareList = { rows: CareRow[]; index: number; size: PageSize; more: boolean };

/** The Care tab: the records the party `uid` cares for, each with its care role and who holds it. */
export function PartyCare({
    uid,
    kind,
    part,
}: Readonly<{ uid: string; kind: NonNullable<PartyRow['kind']>; part: Part<CareList> }>) {
    const t = useViewerMessages().party;
    const { date, number } = useFormat();
    const locale = useLocale();
    if (part.state === 'failed') return <FailureNote failure={part.failure} />;
    const { rows, index, size, more } = part.value;
    const isTeam = kind === 'GROUP' || kind === 'ORGANISATION';
    const reveal = (patient: string) => async () => {
        const identifier = await revealIdentifier(patient);
        if (identifier === null) toast(t.revealRefused);
        return identifier;
    };
    const columns: DataTableColumn<CareRow>[] = [
        {
            id: 'patient',
            header: t.patient,
            cell: ({ row }) => {
                const { patient, name, identifierLast } = row.original;
                return (
                    <span className="flex flex-col items-start gap-0.5">
                        <Link href={partyHref(patient)} className="font-medium underline-offset-4 hover:underline">
                            {name ?? t.unnamed}
                        </Link>
                        {identifierLast === null ? null : (
                            <MaskedIdentifier
                                last={identifierLast}
                                label={fill(t.identifierLabel, { name: name ?? t.unnamed })}
                                reveal={reveal(patient)}
                            />
                        )}
                    </span>
                );
            },
        },
        {
            id: 'role',
            header: t.careRole,
            meta: { phone: 'under' },
            cell: ({ row }) =>
                row.original.role ? (
                    <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                        {row.original.role.text}
                        {row.original.role.code ? (
                            <Badge variant="outline" className="font-mono">
                                {row.original.role.code}
                            </Badge>
                        ) : null}
                    </span>
                ) : null,
        },
        {
            id: 'from',
            header: t.since,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => (row.original.from === null ? t.unknown : date(row.original.from)),
        },
        {
            id: 'members',
            header: isTeam ? t.members : t.heldBy,
            meta: { phone: 'under' },
            cell: ({ row }) => {
                const { team } = row.original;
                if (team === null) return t.heldDirectly;
                if (team.uid === uid) return <span className="tabular-nums">{number(team.members)}</span>;
                return (
                    <span className="flex flex-col items-start gap-0.5">
                        <Link href={partyHref(team.uid)} className="underline-offset-4 hover:underline">
                            {team.name ?? t.unnamed}
                        </Link>
                        <span className="text-muted-foreground text-sm">
                            {counted(locale, team.members, t.memberCount, number(team.members))}
                        </span>
                    </span>
                );
            },
        },
    ];
    return (
        <div className="flex flex-col gap-3">
            <p className="text-muted-foreground text-sm">{isTeam ? t.careOfTeam : t.careOfCarer}</p>
            <DataTable
                caption={t.careCaption}
                columns={columns}
                rows={rows}
                rowId={(row) => `${row.patient} ${row.team?.uid ?? ''} ${row.role?.code ?? ''} ${row.from ?? ''}`}
                page={{ index, size, more }}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={(next) => router.get(partyHref(uid, 'care'), { page: next.index, size: next.size })}
                empty={<p className="text-muted-foreground text-sm">{index === 0 ? t.noCare : t.noMoreCare}</p>}
            />
        </div>
    );
}

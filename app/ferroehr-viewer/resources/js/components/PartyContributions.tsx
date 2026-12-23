// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { DataTable, DataTableDateRange, useFormat, type DataTableColumn, type PageSize } from '@ferrohealth/ui';
import { Link, router } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { compositionHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { partyHref } from '@/lib/party';
import type { Part } from '@/types/view';

/** One change of a composition (`views::party_commits::Row`). */
type ChangeRow = {
    committed: string;
    committer: string | null;
    change: string;
    ehrId: string;
    uid: string;
    name: string | null;
};

/** The Contributions tab (`views::party_commits::Contributions`). */
export type Contributions = {
    days: { from: string; to: string };
    changes: Part<{ rows: ChangeRow[]; index: number; size: PageSize; more: boolean }>;
};

/** The version number at the end of a version id. */
const versionOf = (uid: string) => uid.split('::')[2] ?? '';

/**
 * The Contributions tab: the changes the party `uid` and its members committed to compositions on the
 * days the reader picks, newest first. It says what it leaves out, and that each record is logged.
 */
export function PartyContributions({
    uid,
    contributions: { days, changes },
}: Readonly<{ uid: string; contributions: Contributions }>) {
    const t = useViewerMessages().party;
    const words = useViewerMessages().contributions.changes;
    const { moment, dayRange } = useFormat();
    const visit = (next: { from?: string; to?: string; page?: number; size?: number }) =>
        router.get(partyHref(uid, 'contributions'), next);
    const page =
        changes.state === 'read'
            ? { index: changes.value.index, size: changes.value.size, more: changes.value.more }
            : { index: 0, size: 25 as PageSize, more: false };
    const columns: DataTableColumn<ChangeRow>[] = [
        {
            id: 'committed',
            header: t.committed,
            meta: { oneLine: true },
            cell: ({ row }) => <span className="tabular-nums">{moment(row.original.committed)}</span>,
        },
        {
            id: 'committer',
            header: t.by,
            meta: { phone: 'under' },
            cell: ({ row }) => row.original.committer ?? t.unnamed,
        },
        {
            id: 'change',
            header: t.change,
            cell: ({ row: { original } }) => (
                <>
                    {words[original.change] ?? original.change}
                    {': '}
                    <Link
                        href={compositionHref(original.ehrId, original.uid)}
                        className="font-medium underline-offset-4 hover:underline"
                    >
                        {fill(t.changedComposition, {
                            name: original.name ?? t.unnamed,
                            version: versionOf(original.uid),
                        })}
                    </Link>
                </>
            ),
        },
    ];
    return (
        <div className="flex flex-col gap-3">
            <p className="text-muted-foreground text-sm">{t.contributionsLine}</p>
            <DataTable
                caption={t.contributionsCaption}
                columns={columns}
                rows={changes.state === 'read' ? changes.value.rows : []}
                rowId={(row) => row.uid}
                page={page}
                sorting={[]}
                onSortingChange={() => undefined}
                onPageChange={(next) => visit({ ...days, page: next.index, size: next.size })}
                filters={
                    <DataTableDateRange
                        title={t.days}
                        value={days}
                        onChange={(range) => visit(range ? { from: range.from, to: range.to } : {})}
                        clearLabel={t.lastWeek}
                    />
                }
                empty={
                    changes.state === 'failed' ? (
                        <FailureNote failure={changes.failure} />
                    ) : (
                        <p className="text-muted-foreground text-sm">
                            {page.index === 0
                                ? fill(t.noContributions, { days: dayRange(days.from, days.to) })
                                : t.noMoreContributions}
                        </p>
                    )
                }
            />
        </div>
    );
}

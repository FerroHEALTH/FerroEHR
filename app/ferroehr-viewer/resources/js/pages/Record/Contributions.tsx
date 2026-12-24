// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    ChartCard,
    DataTable,
    DataTableFacet,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part, RecordHead } from '@/types/view';

/** What one committed version is (`views::contributions::Committing`). */
type Committing =
    | { kind: 'composition'; name: string | null }
    | { kind: 'ehrStatus' | 'ehrAccess' | 'directory' }
    | { kind: 'other'; name: string };

/** One contribution of a record (`views::contributions::Row`). */
type ContributionRow = {
    uid: string;
    committed: string;
    committer: string | null;
    byPerson: boolean;
    change: string;
    versions: Part<Committing[]>;
};

/** The contributions of a window of days (`views::contributions::Window`). */
type ContributionWindow = {
    days: number;
    from: string;
    rows: ContributionRow[];
    capped: boolean;
    total: number;
};

/** The page's props (`handlers::contributions::index`). */
type Props = {
    ehrId: string;
    record: Part<RecordHead>;
    contributions: Part<ContributionWindow>;
    now: string;
};

/** The calendar day of an instant, `YYYY-MM-DD` in UTC. */
function utcDayOf(iso: string): string {
    return new Date(iso).toISOString().slice(0, 10);
}

/** The contributions of each day from the window's first day to today, oldest first. */
function perDay(window: ContributionWindow, now: string): { day: string; count: number }[] {
    const counts = new Map<string, number>();
    for (const row of window.rows) counts.set(utcDayOf(row.committed), (counts.get(utcDayOf(row.committed)) ?? 0) + 1);
    const days: { day: string; count: number }[] = [];
    const last = utcDayOf(now);
    for (let at = new Date(`${utcDayOf(window.from)}T00:00:00Z`); ; at.setUTCDate(at.getUTCDate() + 1)) {
        const day = at.toISOString().slice(0, 10);
        days.push({ day, count: counts.get(day) ?? 0 });
        if (day >= last) break;
    }
    return days;
}

/**
 * A record's contributions of the last thirty days, newest first: a chart of them per day, and a
 * table of each one's commit time, committer, change type and the versions it commits, narrowed by
 * change type and committer in the browser.
 */
export default function RecordContributions({ ehrId, record, contributions, now }: Readonly<Props>) {
    const t = useViewerMessages().contributions;
    const { number, moment } = useFormat();
    const locale = useLocale();
    const { preferences, site } = usePage().props;
    const dayMonth = new Intl.DateTimeFormat(locale, {
        day: 'numeric',
        month: 'short',
        timeZone: preferences.timeZone ?? site.time_zone,
    });
    const [changes, setChanges] = useState<string[]>([]);
    const [committers, setCommitters] = useState<string[]>([]);
    const [search, setSearch] = useState('');
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const window = contributions.state === 'read' ? contributions.value : null;
    const all = window?.rows ?? [];
    const committerOf = (row: ContributionRow) => row.committer ?? (row.byPerson ? t.person : t.unnamed);
    const named = (version: Committing) =>
        version.kind === 'composition'
            ? (version.name ?? t.composition)
            : version.kind === 'other'
              ? version.name
              : t.kinds[version.kind];
    const needle = search.trim().toLowerCase();
    // The search reads what the row shows: the committer, the change and the versions by name.
    const textOf = (row: ContributionRow) =>
        [
            committerOf(row),
            t.changes[row.change] ?? row.change,
            ...(row.versions.state === 'read' ? row.versions.value.map(named) : []),
        ]
            .join(' ')
            .toLowerCase();
    const rows = all.filter(
        (row) =>
            (changes.length === 0 || changes.includes(row.change)) &&
            (committers.length === 0 || committers.includes(committerOf(row))) &&
            (needle === '' || textOf(row).includes(needle)),
    );
    const options = (values: string[]) =>
        [...new Set(values)].sort().map((value) => ({
            value,
            label: value,
            count: values.filter((candidate) => candidate === value).length,
        }));
    const columns: DataTableColumn<ContributionRow>[] = [
        {
            id: 'uid',
            header: t.contribution,
            meta: { oneLine: true },
            cell: ({ row }) => (
                <code className="font-mono text-xs" title={row.original.uid}>
                    {`${row.original.uid.slice(0, 4)}…${row.original.uid.slice(-4)}`}
                </code>
            ),
        },
        {
            id: 'committed',
            header: t.committed,
            meta: { oneLine: true, phone: 'under' },
            cell: ({ row }) => moment(row.original.committed),
        },
        {
            id: 'committer',
            header: t.committer,
            meta: { phone: 'under' },
            cell: ({ row }) => committerOf(row.original),
        },
        {
            id: 'change',
            header: t.changeColumn,
            meta: { phone: 'under' },
            cell: ({ row }) => t.changes[row.original.change] ?? row.original.change,
        },
        {
            id: 'versions',
            header: t.versions,
            cell: ({ row }) =>
                row.original.versions.state === 'read' ? (
                    row.original.versions.value.map(named).join(', ')
                ) : (
                    <span className="text-muted-foreground">{t.unread}</span>
                ),
        },
        {
            id: 'count',
            header: t.count,
            meta: { oneLine: true, phone: 'hide' },
            cell: ({ row }) =>
                row.original.versions.state === 'read' ? (
                    <span className="tabular-nums">{number(row.original.versions.value.length)}</span>
                ) : null,
        },
    ];
    const resetPage = () => setPage({ index: 0, size: page.size });
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="contributions"
                    now={now}
                    primary={
                        <Link href={recordHref(ehrId, 'contributions/new')} className={buttonVariants()}>
                            {t.commitSeveral}
                        </Link>
                    }
                />
                {contributions.state === 'failed' ? (
                    <FailureNote failure={contributions.failure} />
                ) : (
                    <>
                        <ChartCard
                            title={t.perDay}
                            description={counted(locale, all.length, t.lastDays, number(all.length))}
                            data={perDay(contributions.value, now)}
                            xKey="day"
                            series={[{ key: 'count', label: t.series }]}
                            summary={fill(t.summary, { count: number(all.length), days: contributions.value.days })}
                            formatX={(value) => dayMonth.format(new Date(`${value}T12:00:00Z`))}
                        />
                        <DataTable
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.uid}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            search={{
                                kind: 'live',
                                value: search,
                                onChange: (value) => {
                                    setSearch(value);
                                    resetPage();
                                },
                                placeholder: t.filter,
                            }}
                            filters={
                                <>
                                    <DataTableFacet
                                        title={t.change}
                                        options={options(all.map((row) => row.change)).map((option) => ({
                                            ...option,
                                            label: t.changes[option.value] ?? option.value,
                                        }))}
                                        selected={changes}
                                        onChange={(selected) => {
                                            setChanges(selected);
                                            resetPage();
                                        }}
                                        clearLabel={t.clear}
                                    />
                                    <DataTableFacet
                                        title={t.committer}
                                        options={options(all.map(committerOf))}
                                        selected={committers}
                                        onChange={(selected) => {
                                            setCommitters(selected);
                                            resetPage();
                                        }}
                                        clearLabel={t.clear}
                                    />
                                </>
                            }
                            empty={<p className="text-muted-foreground text-sm">{t.none}</p>}
                        />
                        {contributions.value.capped ? (
                            <p className="text-muted-foreground text-sm">
                                {fill(t.capped, { count: number(all.length) })}
                            </p>
                        ) : null}
                    </>
                )}
            </div>
        </>
    );
}

RecordContributions.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'contributions' },
    ],
});

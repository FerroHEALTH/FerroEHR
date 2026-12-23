// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    Badge,
    Button,
    Card,
    CardContent,
    DataTable,
    DataTableDateRange,
    DataTableFacet,
    LoggedNote,
    PageHeader,
    StatusBadge,
    useFormat,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { EraseLogEntry, type Erasable } from '@/components/EraseLogEntry';
import { PatientCell, type Subject } from '@/components/PatientCell';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { useLogWords } from '@/lib/access-log';
import { fill } from '@/lib/format';
import { logEntryHref } from '@/pages/Record/AccessLog';
import type { FrameProps } from '@/types/global';
import type { LogCoded, LogListed, Part } from '@/types/view';

/** The ground a filter keeps (`views::access_log::Ground`). */
type Ground = 'justification' | 'emergency';

/** One record of the review (`views::access_review::Row`). */
type Row = { listed: LogListed; ehrId: string | null; subject: Subject; authorisations: LogCoded[] };

/** What the page shows (`views::access_review::Filters`). */
type Filters = { from: string; to: string; refused: boolean; ground: Ground | null; page: number; size: PageSize };

/** What a verification of the chain found (`views::access_review::Verified`). */
type Verified = { intact: boolean; sealed: string | null };

/** The page's props (`views::access_review::Review`). */
type Review = {
    filters: Filters;
    listing: Part<{ rows: Row[]; total: number; emergency: number; refused: number }>;
    checkpoint: Part<{ sequence: number; sealed: string } | null>;
    verified: Part<Verified> | null;
};

/** The grounds the facet offers. */
const grounds: readonly Ground[] = ['justification', 'emergency'];

/** The query string that draws `filters`. */
const queryOf = (filters: Filters) => ({
    from: filters.from,
    to: filters.to,
    ...(filters.refused ? { refused: 'true' } : {}),
    ...(filters.ground ? { ground: filters.ground } : {}),
    page: String(filters.page),
    size: String(filters.size),
});

/** What the verification of the chain found, or how it failed. */
function VerifiedAlert({ verified }: Readonly<{ verified: Part<Verified> }>) {
    const t = useViewerMessages().accessReview;
    const { moment } = useFormat();
    if (verified.state === 'failed') return <FailureNote failure={verified.failure} />;
    const { intact, sealed } = verified.value;
    if (sealed === null) {
        return (
            <Alert>
                <AlertTitle>{t.unsealed}</AlertTitle>
                <AlertDescription>{t.unsealedLine}</AlertDescription>
            </Alert>
        );
    }
    return (
        <Alert variant={intact ? 'default' : 'destructive'}>
            <AlertTitle>{intact ? t.intact : t.damaged}</AlertTitle>
            <AlertDescription>{fill(intact ? t.intactLine : t.damagedLine, { date: moment(sealed) })}</AlertDescription>
        </Alert>
    );
}

/**
 * The access log review: every access to every record of a range of days, a page at a time, each
 * patient by name, birth date and sex with the masked subject id, and the check of the log's chain.
 */
export default function AccessReview({ review }: Readonly<{ review: Review }>) {
    const t = useViewerMessages().accessReview;
    const log = useViewerMessages().accessLog;
    const words = useLogWords();
    const { number, moment, dayRange } = useFormat();
    const [verifying, setVerifying] = useState(false);
    const [signing, setSigning] = useState(false);
    const [erased, setErased] = useState<Erasable | null>(null);
    const errors: Partial<Record<string, string>> = usePage().props.errors;
    const { filters, listing, checkpoint, verified } = review;
    const read = listing.state === 'read' ? listing.value : null;

    const visit = (changed: Partial<Filters>) =>
        router.get('/access-log', queryOf({ ...filters, page: 0, ...changed }));
    const search = new URLSearchParams(queryOf(filters)).toString();
    const verify = () =>
        router.post(
            `/access-log?${search}`,
            {},
            { preserveScroll: true, onStart: () => setVerifying(true), onFinish: () => setVerifying(false) },
        );
    const sign = () =>
        router.post(
            `/access-log/checkpoint?${search}`,
            {},
            { preserveScroll: true, onStart: () => setSigning(true), onFinish: () => setSigning(false) },
        );

    const columns: DataTableColumn<Row>[] = [
        {
            id: 'time',
            header: t.time,
            enableSorting: false,
            cell: ({ row }) => <span className="tabular-nums">{moment(row.original.listed.recorded)}</span>,
            meta: { oneLine: true },
        },
        {
            id: 'accessor',
            header: log.accessor,
            enableSorting: false,
            cell: ({ row }) => {
                const { listed } = row.original;
                if (listed.kind === 'tombstone') {
                    return (
                        <span className="text-muted-foreground">
                            {log.tombstone} · {fill(log.removed, { date: moment(listed.removed) })}
                        </span>
                    );
                }
                const who = words.who(listed.accessor);
                const standing = words.standing(listed.accessor);
                // A patient who reads their own log has no name here, so both lines would say the same.
                return (
                    <span className="flex min-w-0 flex-col">
                        <span className="font-medium">{who}</span>
                        {standing === who ? null : <span className="text-muted-foreground text-xs">{standing}</span>}
                    </span>
                );
            },
            meta: { phone: 'under' },
        },
        {
            id: 'patient',
            header: t.patient,
            enableSorting: false,
            cell: ({ row }) => <PatientCell subject={row.original.subject} />,
        },
        {
            id: 'ground',
            header: t.ground,
            enableSorting: false,
            cell: ({ row }) => {
                const { listed, authorisations } = row.original;
                const kinds = authorisations.map((kind) => t.kinds[kind.code] ?? kind.rubric).join(', ');
                return listed.kind === 'entry' && listed.ground === 'emergency' ? (
                    <Badge variant="destructive">{kinds}</Badge>
                ) : (
                    kinds
                );
            },
            meta: { phone: 'under' },
        },
        {
            id: 'action',
            header: log.action,
            enableSorting: false,
            cell: ({ row }) => (row.original.listed.kind === 'entry' ? words.action(row.original.listed.action) : null),
            meta: { phone: 'hide' },
        },
        {
            id: 'outcome',
            header: log.outcome,
            enableSorting: false,
            cell: ({ row }) => {
                const { listed } = row.original;
                return listed.kind === 'entry' ? (
                    <StatusBadge tone={listed.outcome.code === 'granted' ? 'ok' : 'bad'}>
                        {words.outcome(listed.outcome)}
                    </StatusBadge>
                ) : null;
            },
            meta: { oneLine: true, phone: 'under' },
        },
        {
            id: 'open',
            header: () => <span className="sr-only">{log.open}</span>,
            enableSorting: false,
            cell: ({ row }) => {
                const { listed, ehrId } = row.original;
                if (listed.kind !== 'entry') return null;
                return (
                    <span className="flex items-center justify-end gap-2">
                        {ehrId === null ? null : (
                            <Link
                                href={logEntryHref(ehrId, listed.uid)}
                                className="text-primary underline-offset-4 hover:underline"
                                aria-label={fill(log.openEntry, { date: moment(listed.recorded) })}
                            >
                                {log.open}
                            </Link>
                        )}
                        <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            aria-label={fill(t.eraseEntry, { date: moment(listed.recorded) })}
                            onClick={() =>
                                setErased({
                                    uid: listed.uid,
                                    recorded: listed.recorded,
                                    who: words.who(listed.accessor),
                                })
                            }
                        >
                            {t.erase}
                        </Button>
                    </span>
                );
            },
            meta: { oneLine: true },
        },
    ];
    const cards = read
        ? [
              { id: 'total', label: t.accesses, value: read.total, line: dayRange(filters.from, filters.to) },
              { id: 'emergency', label: t.emergency, value: read.emergency, line: t.emergencyLine },
              { id: 'refused', label: t.refused, value: read.refused, line: t.refusedLine },
          ]
        : [];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        <Button type="button" variant="outline" disabled={verifying} onClick={verify}>
                            {t.verify}
                        </Button>
                    }
                />
                <div role="status" className="empty:hidden">
                    {verified ? <VerifiedAlert verified={verified} /> : null}
                </div>
                <Card className="py-4">
                    <CardContent className="flex flex-row flex-wrap items-center justify-between gap-4 px-4">
                        <div className="flex min-w-0 flex-col gap-1">
                            <h2 className="text-sm font-medium">{t.checkpoint}</h2>
                            {checkpoint.state === 'failed' ? (
                                <FailureNote failure={checkpoint.failure} />
                            ) : (
                                <p className="text-muted-foreground text-sm">
                                    {checkpoint.value === null
                                        ? t.noCheckpoint
                                        : fill(t.checkpointLine, {
                                              date: moment(checkpoint.value.sealed),
                                              sequence: number(checkpoint.value.sequence),
                                          })}
                                </p>
                            )}
                            <RefusalAlert code={errors.checkpoint} explain={t.signRefused} />
                        </div>
                        <Button type="button" variant="outline" disabled={signing} onClick={sign}>
                            {t.sign}
                        </Button>
                    </CardContent>
                </Card>
                {cards.length > 0 ? (
                    <div className="grid gap-4 sm:grid-cols-3">
                        {cards.map((card) => (
                            <Card key={card.id} className="py-4">
                                <CardContent className="flex flex-col gap-1 px-4">
                                    <span className="text-muted-foreground text-sm">{card.label}</span>
                                    <span className="text-2xl font-semibold tabular-nums">{number(card.value)}</span>
                                    <span className="text-muted-foreground text-xs">{card.line}</span>
                                </CardContent>
                            </Card>
                        ))}
                    </div>
                ) : null}
                <DataTable
                    caption={t.caption}
                    columns={columns}
                    rows={read?.rows ?? []}
                    rowId={(row) => row.listed.uid}
                    page={{ index: filters.page, size: filters.size, total: read?.total ?? 0 }}
                    sorting={[]}
                    filters={
                        <>
                            <DataTableDateRange
                                title={t.days}
                                value={{ from: filters.from, to: filters.to }}
                                onChange={(range) =>
                                    range ? visit({ from: range.from, to: range.to }) : router.get('/access-log')
                                }
                                clearLabel={log.clear}
                            />
                            <DataTableFacet
                                title={log.outcome}
                                options={[{ value: 'refused', label: t.refused }]}
                                selected={filters.refused ? ['refused'] : []}
                                onChange={(selected) => visit({ refused: selected.includes('refused') })}
                                clearLabel={log.clear}
                            />
                            <DataTableFacet
                                title={t.ground}
                                options={grounds.map((ground) => ({ value: ground, label: log.grounds[ground] }))}
                                selected={filters.ground ? [filters.ground] : []}
                                onChange={(selected) =>
                                    visit({ ground: grounds.find((ground) => ground === selected.at(-1)) ?? null })
                                }
                                clearLabel={log.clear}
                            />
                        </>
                    }
                    onSortingChange={() => undefined}
                    onPageChange={({ index, size }) => visit({ page: index, size })}
                    empty={
                        listing.state === 'read' ? (
                            <p className="text-muted-foreground text-sm">{t.none}</p>
                        ) : (
                            <FailureNote failure={listing.failure} />
                        )
                    }
                />
                <LoggedNote>{t.logged}</LoggedNote>
                {erased ? <EraseLogEntry entry={erased} search={search} onClose={() => setErased(null)} /> : null}
            </div>
        </>
    );
}

AccessReview.layout = (): FrameProps => ({ crumbs: [{ nav: 'accessLog' }] });

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    DataTable,
    DataTableDateRange,
    DataTableFacet,
    KeyText,
    Label,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Switch,
    buttonVariants,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link, router } from '@inertiajs/react';
import { DownloadIcon } from 'lucide-react';
import { useState } from 'react';

import { ExportFailure, useDownload } from '@/components/ExportResult';
import { AdministratorsOnly } from '@/components/AdministratorsOnly';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { useViewerMessages } from '@/lang';
import { useLogWords } from '@/lib/access-log';
import { recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
import type { FrameProps } from '@/types/global';
import type { LogListed, LogRow, Part, PatientRow } from '@/types/view';

/** A part of the access log records of a period (`views::access_log::Window`). */
type LogWindow = {
    days: number | null;
    from: string | null;
    to: string | null;
    offset: number;
    at: string;
    rows: LogListed[];
    capped: boolean;
};

/** The days back the page offers (`handlers::access_log::PERIODS`). */
const PERIODS = ['30', '90', '365'];

/** The address of the log of the record `ehrId` over `query`: a period and a place in it, never a name. */
function logHref(ehrId: string, query: Record<string, string>): string {
    return `${recordHref(ehrId, 'access-log')}?${new URLSearchParams(query).toString()}`;
}

/** What the address says of the period of `log`. */
function periodOf(log: LogWindow): Record<string, string> {
    if (log.from !== null && log.to !== null) return { from: log.from, to: log.to };
    return log.days === null ? { all: 'true' } : { days: String(log.days) };
}

/** The choice of a period: days back, everything, or two days of the reader's own. */
function PeriodChoice({ ehrId, log }: Readonly<{ ehrId: string; log: LogWindow }>) {
    const t = useViewerMessages().accessLog;
    const own = log.from !== null && log.to !== null ? { from: log.from, to: log.to } : null;
    const items = [...PERIODS, 'all', ...(own ? ['own'] : [])].map((value) => ({
        value,
        label: t.periodNames[value] ?? value,
    }));
    const open = (query: Record<string, string>) => router.visit(logHref(ehrId, query));
    return (
        <>
            <Select
                items={items}
                value={own ? 'own' : log.days === null ? 'all' : String(log.days)}
                onValueChange={(value) => {
                    if (typeof value === 'string' && value !== 'own')
                        open(value === 'all' ? { all: 'true' } : { days: value });
                }}
            >
                <SelectTrigger aria-label={t.period} size="sm">
                    <SelectValue />
                </SelectTrigger>
                <SelectContent>
                    {items.map((item) => (
                        <SelectItem key={item.value} value={item.value}>
                            {item.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            <DataTableDateRange
                title={t.ownPeriod}
                value={own}
                onChange={(range) => open(range ? { from: range.from, to: range.to } : { days: '30' })}
                clearLabel={t.clearPeriod}
            />
        </>
    );
}

/** The parts before and after this one, where the period holds more than the CDR answers at once. */
function Parts({ ehrId, log }: Readonly<{ ehrId: string; log: LogWindow }>) {
    const t = useViewerMessages().accessLog;
    if (log.offset === 0 && !log.capped) return null;
    const part = (offset: number) => logHref(ehrId, { ...periodOf(log), offset: String(offset), at: log.at });
    const style = buttonVariants({ variant: 'outline', size: 'sm' });
    return (
        <nav aria-label={t.parts} className="flex flex-wrap gap-2">
            {log.offset > 0 ? (
                <Link href={part(Math.max(0, log.offset - PART))} className={style}>
                    {t.newer}
                </Link>
            ) : null}
            {log.capped ? (
                <Link href={part(log.offset + log.rows.length)} className={style}>
                    {t.older}
                </Link>
            ) : null}
        </nav>
    );
}

/** The most records the CDR answers at once (`cdr::access_log::PAGE_ROWS`). */
const PART = 1000;

/** The page's props (`handlers::access_log::index`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    log: Part<LogWindow>;
    now: string;
};

/** The address of the log entry `uid` of the record `ehrId`. */
export function logEntryHref(ehrId: string, uid: string): string {
    return `${recordHref(ehrId, 'access-log')}/${encodeURIComponent(uid)}`;
}

/**
 * A record's access log of the last thirty days, newest first: who accessed it, what they did and
 * reached and how it ended, narrowed by action, outcome, accessor kind and an exceptional ground in
 * the browser, with the person's own reads of their log shown on request.
 */
export default function RecordAccessLog({ ehrId, record, log, now }: Readonly<Props>) {
    const t = useViewerMessages().accessLog;
    const { accessLog } = useReach();
    const words = useLogWords();
    const { busy, failure, save } = useDownload();
    const { number, moment, dayRange } = useFormat();
    const locale = useLocale();
    const [actions, setActions] = useState<string[]>([]);
    const [outcomes, setOutcomes] = useState<string[]>([]);
    const [kinds, setKinds] = useState<string[]>([]);
    const [grounds, setGrounds] = useState<string[]>([]);
    const [own, setOwn] = useState(false);
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const all = log.state === 'read' ? log.value.rows : [];
    const entries = all.filter((row): row is Extract<LogListed, { kind: 'entry' }> => row.kind === 'entry');
    const narrowed = actions.length > 0 || outcomes.length > 0 || kinds.length > 0 || grounds.length > 0;
    const rows = all.filter((row) => {
        if (row.kind === 'tombstone') return !narrowed;
        return (
            (own || !row.ownLogRead) &&
            (actions.length === 0 || actions.includes(row.action.code)) &&
            (outcomes.length === 0 || outcomes.includes(row.outcome.code)) &&
            (kinds.length === 0 || kinds.includes(row.accessor.kind.code)) &&
            (grounds.length === 0 || row.ground !== null)
        );
    });
    const none = narrowed ? t.noneMatch : all.length > 0 ? t.noneButOwn : t.none;
    const options = (values: { value: string; label: string }[]) => {
        const seen = new Map<string, { value: string; label: string; count: number }>();
        for (const { value, label } of values) {
            const known = seen.get(value);
            seen.set(value, { value, label, count: (known?.count ?? 0) + 1 });
        }
        return [...seen.values()].sort((a, b) => a.label.localeCompare(b.label, locale));
    };
    const period = (part: LogWindow) =>
        part.from !== null && part.to !== null
            ? dayRange(part.from, part.to)
            : (t.periodWords[part.days === null ? 'all' : String(part.days)] ?? '');
    const count = (part: LogWindow) => {
        if (part.offset === 0 && !part.capped) {
            const listed =
                rows.length < all.length
                    ? fill(t.countOf, { count: number(rows.length), total: number(all.length) })
                    : counted(locale, rows.length, t.count, number(rows.length));
            return `${listed}, ${period(part)}`;
        }
        const place = { first: number(part.offset + 1), last: number(part.offset + all.length), period: period(part) };
        return `${fill(part.capped ? t.partOf : t.lastPart, place)} ${t.filtersPart}`;
    };
    const resetPage = () => setPage({ index: 0, size: page.size });
    const narrow = (set: (selected: string[]) => void) => (selected: string[]) => {
        set(selected);
        resetPage();
    };
    const entryCell = (render: (row: LogRow) => React.ReactNode) =>
        function Cell({ row }: { row: { original: LogListed } }) {
            const listed = row.original;
            return listed.kind === 'entry' ? render(listed) : null;
        };
    const columns: DataTableColumn<LogListed>[] = [
        {
            id: 'recorded',
            header: t.recorded,
            meta: { oneLine: true },
            cell: ({ row }) => <span className="tabular-nums">{moment(row.original.recorded)}</span>,
        },
        {
            id: 'accessor',
            header: t.accessor,
            cell: ({ row }) => {
                const listed = row.original;
                if (listed.kind === 'tombstone') {
                    return (
                        <span className="text-muted-foreground">
                            {t.tombstone} · {fill(t.removed, { date: moment(listed.removed) })}
                        </span>
                    );
                }
                return (
                    <span className="flex min-w-0 flex-col">
                        <span className="font-medium">{words.who(listed.accessor)}</span>
                        <span className="text-muted-foreground text-xs">{words.standing(listed.accessor)}</span>
                    </span>
                );
            },
        },
        {
            id: 'action',
            header: t.action,
            meta: { oneLine: true, phone: 'under' },
            cell: entryCell((row) => words.action(row.action)),
        },
        {
            id: 'reached',
            header: t.reached,
            cell: entryCell((row) => <KeyText text={words.reached(row.reached)} />),
            meta: { phone: 'hide' },
        },
        {
            id: 'outcome',
            header: t.outcome,
            meta: { oneLine: true, phone: 'under' },
            cell: entryCell((row) => (
                <span className="inline-flex flex-wrap items-center gap-2">
                    <span className="inline-flex items-center gap-1.5">
                        <span
                            aria-hidden
                            className={`size-2 rounded-full ${row.outcome.code === 'granted' ? 'bg-green-600' : 'bg-red-600'}`}
                        />
                        {words.outcome(row.outcome)}
                    </span>
                    {row.ground ? (
                        <Badge variant={row.ground === 'emergency' ? 'destructive' : 'outline'}>
                            {t.grounds[row.ground]}
                        </Badge>
                    ) : null}
                </span>
            )),
        },
        {
            id: 'open',
            header: () => <span className="sr-only">{t.open}</span>,
            cell: entryCell((row) => (
                <Link
                    href={logEntryHref(ehrId, row.uid)}
                    className="text-primary underline-offset-4 hover:underline"
                    aria-label={fill(t.openEntry, { date: moment(row.recorded) })}
                >
                    {t.open}
                </Link>
            )),
        },
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="accessLog" now={now} />
                <div className="flex flex-wrap items-start justify-between gap-3">
                    <p className="text-muted-foreground max-w-prose text-sm">{t.line}</p>
                    {log.state === 'read' ? (
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            disabled={busy}
                            onClick={() => save({ action: '/access-log/export', run: { ehrId } })}
                        >
                            <DownloadIcon aria-hidden="true" />
                            {t.export}
                        </Button>
                    ) : null}
                </div>
                <ExportFailure failure={failure} />
                {!accessLog ? (
                    <AdministratorsOnly />
                ) : log.state === 'failed' ? (
                    <FailureNote failure={log.failure} />
                ) : (
                    <>
                        <DataTable
                            caption={fill(t.caption, { period: period(log.value) })}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.uid}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            filters={
                                <>
                                    <PeriodChoice ehrId={ehrId} log={log.value} />
                                    <DataTableFacet
                                        title={t.action}
                                        options={options(
                                            entries.map((row) => ({
                                                value: row.action.code,
                                                label: words.action(row.action),
                                            })),
                                        )}
                                        selected={actions}
                                        onChange={narrow(setActions)}
                                        clearLabel={t.clear}
                                    />
                                    <DataTableFacet
                                        title={t.outcome}
                                        options={options(
                                            entries.map((row) => ({
                                                value: row.outcome.code,
                                                label: words.outcome(row.outcome),
                                            })),
                                        )}
                                        selected={outcomes}
                                        onChange={narrow(setOutcomes)}
                                        clearLabel={t.clear}
                                    />
                                    <DataTableFacet
                                        title={t.accessor}
                                        options={options(
                                            entries.map((row) => ({
                                                value: row.accessor.kind.code,
                                                label: words.kind(row.accessor.kind),
                                            })),
                                        )}
                                        selected={kinds}
                                        onChange={narrow(setKinds)}
                                        clearLabel={t.clear}
                                    />
                                    <DataTableFacet
                                        title={t.ground}
                                        options={options(
                                            entries
                                                .filter((row) => row.ground !== null)
                                                .map(() => ({ value: 'exceptional', label: t.exceptional })),
                                        )}
                                        selected={grounds}
                                        onChange={narrow(setGrounds)}
                                        clearLabel={t.clear}
                                    />
                                    <div className="flex items-center gap-2">
                                        <Switch
                                            id="own-reads"
                                            checked={own}
                                            onCheckedChange={(checked) => {
                                                setOwn(checked);
                                                resetPage();
                                            }}
                                        />
                                        <Label htmlFor="own-reads" className="font-normal">
                                            {t.own}
                                        </Label>
                                    </div>
                                </>
                            }
                            empty={
                                <p className="text-muted-foreground text-sm">
                                    {fill(none, { period: period(log.value) })}
                                </p>
                            }
                        />
                        <p className="text-muted-foreground text-sm">{count(log.value)}</p>
                        <Parts ehrId={ehrId} log={log.value} />
                    </>
                )}
            </div>
        </>
    );
}

RecordAccessLog.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'accessLog' },
    ],
});

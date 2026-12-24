// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    DataTable,
    DataTableFacet,
    KeyText,
    Label,
    Switch,
    useFormat,
    useLocale,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, Link } from '@inertiajs/react';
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

/** The access log records of a window of days (`views::access_log::Window`). */
type LogWindow = { days: number; rows: LogListed[]; capped: boolean };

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
    const { number, moment } = useFormat();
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
    const options = (values: { value: string; label: string }[]) => {
        const seen = new Map<string, { value: string; label: string; count: number }>();
        for (const { value, label } of values) {
            const known = seen.get(value);
            seen.set(value, { value, label, count: (known?.count ?? 0) + 1 });
        }
        return [...seen.values()].sort((a, b) => a.label.localeCompare(b.label, locale));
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
                            caption={t.caption}
                            columns={columns}
                            rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                            rowId={(row) => row.uid}
                            page={{ ...page, total: rows.length }}
                            sorting={[]}
                            onPageChange={setPage}
                            onSortingChange={() => undefined}
                            filters={
                                <>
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
                            empty={<p className="text-muted-foreground text-sm">{t.none}</p>}
                        />
                        <p className="text-muted-foreground text-sm">
                            {log.value.capped
                                ? fill(t.capped, { count: number(all.length) })
                                : counted(locale, rows.length, t.count, number(rows.length))}
                        </p>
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

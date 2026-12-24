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
    CardHeader,
    CardTitle,
    DefinitionList,
    PageHeader,
    StatCards,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, router, usePage } from '@inertiajs/react';
import { useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill, period } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** One sink (`cdr::audit_delivery::SinkState`). */
type Sink = {
    sink: string;
    configured: boolean;
    format: string;
    destination: { host: string; port: number; certificateExpires: string | null } | null;
    deliveredToday: number;
    lastDeliveredAt: string | null;
    behind: number;
    oldestWaitingAt: string | null;
    parked: number;
    lastError: { class: string; status: number | null; at: string } | null;
};

/** One parked record (`cdr::audit_delivery::ParkedRecord`). */
type Parked = { sink: string; chain: string; recordId: number; reason: string; parkedAt: string; retry: boolean };

/** The page's props (`handlers::audit_delivery::index`). */
type Props = { delivery: Part<{ sinks: Sink[]; localRetention: string | null; parked: Parked[] }> };

/** The parked records shown before the reader asks for all of them. */
const FIRST = 10;

/** How one sink is doing: its figures, why it cannot deliver, and where it delivers. */
function SinkState({ sink }: Readonly<{ sink: Sink }>) {
    const t = useViewerMessages().auditDelivery;
    const { moment, number } = useFormat();
    const { destination, lastError } = sink;
    const name = t.sinks[sink.sink] ?? sink.sink;
    return (
        <section aria-label={name} className="flex flex-col gap-4">
            <h2 className="flex items-center gap-2 text-lg font-semibold">
                {name}
                {sink.configured ? null : <Badge variant="secondary">{t.unconfigured}</Badge>}
            </h2>
            {lastError ? (
                <Alert variant="destructive">
                    <AlertTitle>{t.failing}</AlertTitle>
                    <AlertDescription>
                        {fill(t.failures[lastError.class] ?? lastError.class, { status: lastError.status ?? '' })}{' '}
                        {fill(t.failedAt, { date: moment(lastError.at) })}
                    </AlertDescription>
                </Alert>
            ) : null}
            <StatCards
                stats={[
                    {
                        id: 'today',
                        label: t.today,
                        value: number(sink.deliveredToday),
                        line: sink.lastDeliveredAt ? fill(t.last, { date: moment(sink.lastDeliveredAt) }) : t.todayLine,
                    },
                    {
                        id: 'waiting',
                        label: t.waiting,
                        value: number(sink.behind),
                        line: sink.oldestWaitingAt
                            ? fill(t.oldest, { date: moment(sink.oldestWaitingAt) })
                            : t.nothingWaits,
                    },
                    { id: 'parked', label: t.parkedCount, value: number(sink.parked), line: t.parkedLine },
                ]}
            />
            <Card>
                <CardContent>
                    <DefinitionList
                        items={[
                            {
                                id: 'destination',
                                label: t.destination,
                                value: destination ? `${destination.host}:${destination.port}` : t.unconfigured,
                            },
                            { id: 'format', label: t.format, value: t.formats[sink.format] ?? sink.format },
                            {
                                id: 'certificate',
                                label: t.certificate,
                                value: destination?.certificateExpires
                                    ? fill(t.validTo, { date: moment(destination.certificateExpires) })
                                    : t.noCertificate,
                            },
                        ]}
                    />
                </CardContent>
            </Card>
        </section>
    );
}

/** The parked records, the first of them until the reader asks for all. */
function ParkedRecords({ parked }: Readonly<{ parked: Parked[] }>) {
    const t = useViewerMessages().auditDelivery;
    const { moment, number } = useFormat();
    const [all, setAll] = useState(false);
    const shown = all ? parked : parked.slice(0, FIRST);
    return (
        <Card>
            <CardHeader>
                <CardTitle>
                    <h2>{t.parked}</h2>
                </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col items-start gap-4">
                {parked.length === 0 ? (
                    <p className="text-muted-foreground text-sm">{t.noParked}</p>
                ) : (
                    <Table>
                        <TableCaption className="sr-only">{t.parkedTable}</TableCaption>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.record}</TableHead>
                                <TableHead phone="under">{t.log}</TableHead>
                                <TableHead phone="under">{t.sink}</TableHead>
                                <TableHead>{t.reason}</TableHead>
                                <TableHead phone="under">{t.since}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {shown.map((record) => {
                                const log = t.logs[record.chain] ?? record.chain;
                                const sink = t.sinks[record.sink] ?? record.sink;
                                return (
                                    <TableRow key={`${record.sink} ${record.chain} ${record.recordId}`}>
                                        <TableCell
                                            className="font-mono text-xs"
                                            under={[
                                                { label: t.log, value: log },
                                                { label: t.sink, value: sink },
                                                { label: t.since, value: moment(record.parkedAt) },
                                            ]}
                                        >
                                            {record.recordId}
                                        </TableCell>
                                        <TableCell phone="under">{log}</TableCell>
                                        <TableCell phone="under">{sink}</TableCell>
                                        <TableCell>
                                            <span className="flex flex-wrap items-center gap-2">
                                                {t.reasons[record.reason] ?? record.reason}
                                                {record.retry ? <Badge variant="secondary">{t.asked}</Badge> : null}
                                            </span>
                                        </TableCell>
                                        <TableCell phone="under" oneLine>
                                            {moment(record.parkedAt)}
                                        </TableCell>
                                    </TableRow>
                                );
                            })}
                        </TableBody>
                    </Table>
                )}
                {shown.length < parked.length ? (
                    <Button type="button" variant="outline" onClick={() => setAll(true)}>
                        {fill(t.showAll, { count: number(parked.length) })}
                    </Button>
                ) : null}
            </CardContent>
        </Card>
    );
}

/**
 * The delivery of the CDR's audit records to the Audit Record Repository: how each sink is doing,
 * the records the CDR parked, and the retry that offers every one of them again.
 */
export default function AuditDelivery({ delivery }: Readonly<Props>) {
    const t = useViewerMessages().auditDelivery;
    const locale = useLocale();
    const errors: Partial<Record<string, string>> = usePage().props.errors;
    const [retrying, setRetrying] = useState(false);
    const read = delivery.state === 'read' ? delivery.value : null;
    const retry = () =>
        router.post(
            '/audit/delivery/retry',
            {},
            { preserveScroll: true, onStart: () => setRetrying(true), onFinish: () => setRetrying(false) },
        );
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        read && read.parked.length > 0 ? (
                            <Button type="button" disabled={retrying} onClick={retry}>
                                {t.retry}
                            </Button>
                        ) : undefined
                    }
                />
                <RefusalAlert code={errors.cdr} />
                {delivery.state === 'failed' ? <FailureNote failure={delivery.failure} /> : null}
                {read ? (
                    <>
                        {read.sinks.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.noSinks}</p>
                        ) : (
                            read.sinks.map((sink) => <SinkState key={sink.sink} sink={sink} />)
                        )}
                        <ParkedRecords parked={read.parked} />
                        <p className="text-muted-foreground text-sm">
                            {read.parked.length > 0 ? `${t.retryLine} ` : ''}
                            {read.localRetention === null
                                ? t.keptAlways
                                : fill(t.kept, { period: period(locale, read.localRetention) })}
                        </p>
                    </>
                ) : null}
            </div>
        </>
    );
}

AuditDelivery.layout = (): FrameProps => ({
    crumbs: [{ nav: 'audit', href: '/audit' }, { nav: 'auditDelivery' }],
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, router } from '@inertiajs/react';
import { RefreshCwIcon } from 'lucide-react';
import type { ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { stateTone, type Readiness } from '@/lib/server';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The page's props (`handlers::server::health`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    live: Part<boolean>;
    readiness: Part<Readiness>;
    checked: string;
};

/** One of the three figures above the checks. */
function Figure({ title, line, children }: Readonly<{ title: string; line?: string; children: ReactNode }>) {
    return (
        <Card>
            <CardHeader>
                <CardDescription>{title}</CardDescription>
                <div className="text-xl leading-normal font-medium">{children}</div>
                {line ? <p className="text-muted-foreground text-xs">{line}</p> : null}
            </CardHeader>
        </Card>
    );
}

/**
 * The CDR's health: whether it answers, whether it is ready and in which phase, and each dependency
 * its readiness probe checks with its state and detail. Check again reads both once more.
 */
export default function Health({ off, live, readiness, checked }: Readonly<Props>) {
    const messages = useViewerMessages();
    const t = messages.serverHealth;
    const server = messages.server;
    const { time } = useFormat();
    const detailed = !off.includes('health');
    const indicators = readiness.state === 'read' ? readiness.value.indicators : [];
    const inState = (state: string) => indicators.filter((indicator) => indicator.state === state).length;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={fill(t.line, { time: time(checked) })}
                    primary={
                        <Button type="button" variant="outline" onClick={() => router.reload()}>
                            <RefreshCwIcon aria-hidden="true" />
                            {t.checkAgain}
                        </Button>
                    }
                />
                <div className="grid gap-4 sm:grid-cols-3">
                    <Figure title={t.liveness}>
                        {live.state === 'read' ? (
                            <StatusBadge tone={live.value ? 'ok' : 'bad'}>
                                {live.value ? t.answers : t.down}
                            </StatusBadge>
                        ) : (
                            <StatusBadge tone="bad">
                                {live.failure.status !== null
                                    ? fill(t.refuses, { status: live.failure.status })
                                    : live.failure.kind === 'unreadable'
                                      ? t.unreadable
                                      : t.silent}
                            </StatusBadge>
                        )}
                    </Figure>
                    <Figure
                        title={server.readiness}
                        line={
                            readiness.state === 'read'
                                ? t.passing(inState('up'), inState('degraded'), indicators.length)
                                : undefined
                        }
                    >
                        {readiness.state === 'read' ? (
                            <StatusBadge tone={stateTone[readiness.value.state]}>
                                {readiness.value.state === 'down' ? t.notReady : t.ready}
                            </StatusBadge>
                        ) : (
                            <span className="text-muted-foreground text-sm">-</span>
                        )}
                    </Figure>
                    <Figure title={t.phase}>
                        {readiness.state === 'read'
                            ? (server.phases[readiness.value.phase] ?? readiness.value.phase)
                            : '-'}
                    </Figure>
                </div>
                <ManagementOff endpoints={off} />
                {readiness.state === 'failed' ? (
                    readiness.failure.kind === 'off' ? null : (
                        <FailureNote failure={readiness.failure} />
                    )
                ) : (
                    <Card>
                        <CardContent>
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.check}</TableHead>
                                        <TableHead>{server.state}</TableHead>
                                        {detailed ? <TableHead phone="under">{t.detail}</TableHead> : null}
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {readiness.value.indicators.map((indicator) => (
                                        <TableRow key={indicator.name}>
                                            <TableCell
                                                className="font-medium"
                                                under={[{ label: t.detail, value: indicator.detail ?? '' }]}
                                            >
                                                {indicator.name}
                                            </TableCell>
                                            <TableCell>
                                                <StatusBadge tone={stateTone[indicator.state]}>
                                                    {server.states[indicator.state] ?? indicator.state}
                                                </StatusBadge>
                                            </TableCell>
                                            {detailed ? (
                                                <TableCell phone="under" className="text-muted-foreground">
                                                    {indicator.detail ?? ''}
                                                </TableCell>
                                            ) : null}
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        </CardContent>
                    </Card>
                )}
            </div>
        </>
    );
}

Health.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverHealth' }] });

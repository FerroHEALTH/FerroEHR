// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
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
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { stateTone } from '@/lib/server';
import type { FrameProps } from '@/types/global';
import type { Part, Readiness } from '@/types/view';

/** The page's props (`handlers::server::health`). */
type Props = {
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
                <CardTitle className="text-xl">{children}</CardTitle>
                {line ? <p className="text-muted-foreground text-xs">{line}</p> : null}
            </CardHeader>
        </Card>
    );
}

/**
 * The CDR's health: whether it answers, whether it is ready and in which phase, and each dependency
 * its readiness probe checks with its state and detail. Check again reads both once more.
 */
export default function Health({ live, readiness, checked }: Readonly<Props>) {
    const t = useViewerMessages().server;
    const { time } = useFormat();
    const passing =
        readiness.state === 'read'
            ? readiness.value.indicators.filter((indicator) => indicator.state !== 'down').length
            : 0;
    return (
        <>
            <Head title={t.health.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.health.title}
                    description={fill(t.health.line, { time: time(checked) })}
                    primary={
                        <Button type="button" variant="outline" onClick={() => router.reload()}>
                            <RefreshCwIcon aria-hidden="true" />
                            {t.health.checkAgain}
                        </Button>
                    }
                />
                <div className="grid gap-4 sm:grid-cols-3">
                    <Figure title={t.health.liveness}>
                        {live.state === 'read' ? (
                            <StatusBadge tone={live.value ? 'ok' : 'bad'}>
                                {live.value ? t.health.answers : t.health.silent}
                            </StatusBadge>
                        ) : (
                            <StatusBadge tone="bad">{t.health.silent}</StatusBadge>
                        )}
                    </Figure>
                    <Figure
                        title={t.readiness}
                        line={
                            readiness.state === 'read'
                                ? t.health.passing(passing, readiness.value.indicators.length)
                                : undefined
                        }
                    >
                        {readiness.state === 'read' ? (
                            <StatusBadge tone={stateTone[readiness.value.state]}>
                                {readiness.value.state === 'down' ? t.health.notReady : t.health.ready}
                            </StatusBadge>
                        ) : (
                            <span className="text-muted-foreground text-sm">-</span>
                        )}
                    </Figure>
                    <Figure title={t.health.phase}>
                        {readiness.state === 'read' ? (t.phases[readiness.value.phase] ?? readiness.value.phase) : '-'}
                    </Figure>
                </div>
                {readiness.state === 'failed' ? (
                    <FailureNote failure={readiness.failure} />
                ) : (
                    <Card>
                        <CardContent>
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.health.check}</TableHead>
                                        <TableHead>{t.state}</TableHead>
                                        <TableHead>{t.health.detail}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {readiness.value.indicators.map((indicator) => (
                                        <TableRow key={indicator.name}>
                                            <TableCell className="font-medium">{indicator.name}</TableCell>
                                            <TableCell>
                                                <StatusBadge tone={stateTone[indicator.state]}>
                                                    {t.states[indicator.state] ?? indicator.state}
                                                </StatusBadge>
                                            </TableCell>
                                            <TableCell className="text-muted-foreground whitespace-normal">
                                                {indicator.detail ?? ''}
                                            </TableCell>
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

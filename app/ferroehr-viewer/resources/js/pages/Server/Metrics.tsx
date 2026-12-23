// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    buttonVariants,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    PageHeader,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import { ActivityIcon } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** What the Metrics page shows (`views::metrics::Metrics`). */
type ServerMetrics = {
    traffic: {
        requests: number;
        errors: number;
        routes: { method: string; template: string; calls: number; p50: number | null; p95: number | null }[];
    } | null;
    gauges: { name: string; help: string | null; labels: string; value: number }[];
};

/** The page's props (`handlers::server::metrics`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    metrics: Part<ServerMetrics>;
    prometheus: string | null;
};

/** A duration in seconds, in milliseconds as the canvas writes it. */
function useMillis() {
    const { number } = useFormat();
    return (seconds: number | null) => (seconds === null ? '–' : `${number(Math.round(seconds * 1000))} ms`);
}

/** One figure with its caption. */
function Figure({ label, value, caption }: Readonly<{ label: string; value: string; caption: string }>) {
    return (
        <Card>
            <CardHeader>
                <CardDescription>{label}</CardDescription>
                <p className="text-2xl leading-normal font-medium tabular-nums">{value}</p>
                <p className="text-muted-foreground text-xs">{caption}</p>
            </CardHeader>
        </Card>
    );
}

/** The traffic figures and the slowest routes. */
function Traffic({ traffic }: Readonly<{ traffic: NonNullable<ServerMetrics['traffic']> }>) {
    const t = useViewerMessages().serverMetrics;
    const { number } = useFormat();
    const millis = useMillis();
    const locale = useLocale();
    const percent = new Intl.NumberFormat(locale, {
        style: 'percent',
        minimumFractionDigits: 1,
        maximumFractionDigits: 1,
    });
    const rate = traffic.requests > 0 ? traffic.errors / traffic.requests : 0;
    return (
        <>
            <div className="grid gap-4 sm:grid-cols-3">
                <Figure label={t.requests} value={number(traffic.requests)} caption={t.sinceStart} />
                <Figure label={t.errors} value={number(traffic.errors)} caption={t.sinceStart} />
                <Figure label={t.errorRate} value={percent.format(rate)} caption={t.sinceStart} />
            </div>
            <Card>
                <CardHeader>
                    <CardTitle>{t.slowest}</CardTitle>
                </CardHeader>
                <CardContent>
                    <Table>
                        <TableHeader>
                            <TableRow>
                                <TableHead>{t.route}</TableHead>
                                <TableHead phone="under" className="text-right">
                                    {t.calls}
                                </TableHead>
                                <TableHead phone="under" className="text-right">
                                    {t.p50}
                                </TableHead>
                                <TableHead className="text-right">{t.p95}</TableHead>
                            </TableRow>
                        </TableHeader>
                        <TableBody>
                            {traffic.routes.map((route) => (
                                <TableRow key={`${route.method} ${route.template}`}>
                                    <TableCell
                                        under={[
                                            {
                                                label: t.calls,
                                                value: (
                                                    <>
                                                        {number(route.calls)}{' '}
                                                        <span aria-hidden="true">{t.calls.toLowerCase()}</span>
                                                    </>
                                                ),
                                            },
                                            {
                                                label: t.p50,
                                                value: (
                                                    <>
                                                        <span aria-hidden="true">{t.p50} </span>
                                                        {millis(route.p50)}
                                                    </>
                                                ),
                                            },
                                        ]}
                                    >
                                        <code className="font-mono text-xs">{`${route.method} ${route.template}`}</code>
                                    </TableCell>
                                    <TableCell phone="under" className="text-right tabular-nums">
                                        {number(route.calls)}
                                    </TableCell>
                                    <TableCell phone="under" className="text-right tabular-nums">
                                        {millis(route.p50)}
                                    </TableCell>
                                    <TableCell className="text-right tabular-nums">{millis(route.p95)}</TableCell>
                                </TableRow>
                            ))}
                        </TableBody>
                    </Table>
                </CardContent>
            </Card>
        </>
    );
}

/**
 * The Metrics page: the requests, server errors and slowest routes the CDR's request duration histogram
 * counts since it started, and every gauge it exports, with a link to the Prometheus endpoint that a
 * metrics stack scrapes for the series over time.
 */
export default function Metrics({ off, metrics, prometheus }: Readonly<Props>) {
    const t = useViewerMessages().serverMetrics;
    const { number } = useFormat();
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        prometheus ? (
                            <a
                                href={prometheus}
                                target="_blank"
                                rel="noreferrer"
                                className={buttonVariants({ variant: 'outline' })}
                            >
                                <ActivityIcon aria-hidden="true" />
                                {t.prometheus}
                            </a>
                        ) : undefined
                    }
                />
                <ManagementOff endpoints={off} />
                {metrics.state === 'failed' ? (
                    metrics.failure.kind === 'off' ? null : (
                        <FailureNote failure={metrics.failure} />
                    )
                ) : (
                    <>
                        {metrics.value.traffic ? (
                            <Traffic traffic={metrics.value.traffic} />
                        ) : (
                            <p className="text-muted-foreground text-sm">{t.noTraffic}</p>
                        )}
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.gauges}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                {metrics.value.gauges.length === 0 ? (
                                    <p className="text-muted-foreground text-sm">{t.noGauges}</p>
                                ) : (
                                    <Table>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.metric}</TableHead>
                                                <TableHead phone="under">{t.labels}</TableHead>
                                                <TableHead className="text-right">{t.value}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {metrics.value.gauges.map((gauge) => (
                                                <TableRow key={`${gauge.name} ${gauge.labels}`}>
                                                    <TableCell
                                                        title={gauge.help ?? undefined}
                                                        under={[{ label: t.labels, value: gauge.labels }]}
                                                    >
                                                        <code className="font-mono text-xs">{gauge.name}</code>
                                                    </TableCell>
                                                    <TableCell phone="under" className="text-muted-foreground text-xs">
                                                        {gauge.labels}
                                                    </TableCell>
                                                    <TableCell className="text-right tabular-nums">
                                                        {number(gauge.value)}
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                )}
                            </CardContent>
                        </Card>
                    </>
                )}
            </div>
        </>
    );
}

Metrics.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverMetrics' }] });

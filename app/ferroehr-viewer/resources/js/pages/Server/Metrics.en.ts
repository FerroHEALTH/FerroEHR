// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Metrics.tsx` in English. */
export const serverMetrics = {
    title: 'Metrics',
    line: 'The values the CDR exports now, counted since it started. Prometheus keeps them over time.',
    prometheus: 'Prometheus endpoint',
    requests: 'Requests',
    errors: 'Server errors',
    errorRate: 'Error rate',
    sinceStart: 'since the CDR started',
    slowest: 'Slowest routes',
    route: 'Route',
    calls: 'Calls',
    p50: 'p50',
    p95: 'p95',
    noTraffic: 'The CDR exports no request durations.',
    gauges: 'Gauges',
    metric: 'Metric',
    labels: 'Labels',
    value: 'Value',
    noGauges: 'The CDR exports no gauge.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverMetrics: 'Metrics',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverMetrics: typeof serverMetrics;
    }
    interface PageNav {
        serverMetrics: string;
    }
}

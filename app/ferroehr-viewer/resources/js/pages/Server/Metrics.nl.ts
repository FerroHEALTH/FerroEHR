// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Metrics.en';

/** The words of `pages/Server/Metrics.tsx` in Dutch. */
export const serverMetrics: typeof en.serverMetrics = {
    title: 'Metrieken',
    line: 'De waarden die het CDR nu exporteert, geteld sinds de start. Prometheus bewaart ze over tijd.',
    prometheus: 'Prometheus-eindpunt',
    requests: 'Verzoeken',
    errors: 'Serverfouten',
    errorRate: 'Foutpercentage',
    sinceStart: 'sinds het CDR startte',
    slowest: 'Traagste routes',
    route: 'Route',
    calls: 'Aanroepen',
    p50: 'p50',
    p95: 'p95',
    noTraffic: 'Het CDR exporteert geen verzoekduur.',
    gauges: 'Meters',
    metric: 'Metriek',
    labels: 'Labels',
    value: 'Waarde',
    noGauges: 'Het CDR exporteert geen meter.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverMetrics: 'Metrieken',
};

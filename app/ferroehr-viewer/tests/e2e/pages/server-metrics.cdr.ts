// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** The metrics the CDR exports: their names, and each with its samples. */
export const answers: Answer[] = [
    get('/management/metrics', fixture('management-metrics.json')),
    get('/management/metrics/db_pool_connections', fixture('management-metric-pool.json')),
    get('/management/metrics/http_server_active_requests', fixture('management-metric-active.json')),
    get('/management/metrics/http_server_request_duration_seconds', fixture('management-metric-duration.json')),
];

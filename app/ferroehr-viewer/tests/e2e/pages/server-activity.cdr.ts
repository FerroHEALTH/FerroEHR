// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** The gauges of the runtime and the process; the metrics page's file answers the requests and the pools. */
export const answers: Answer[] = [
    get('/management/metrics/tokio_alive_tasks', fixture('management-metric-tasks.json')),
    get('/management/metrics/tokio_global_queue_depth', fixture('management-metric-queue.json')),
    get('/management/metrics/tokio_workers', fixture('management-metric-workers.json')),
    get('/management/metrics/process_resident_memory_bytes', fixture('management-metric-memory.json')),
];

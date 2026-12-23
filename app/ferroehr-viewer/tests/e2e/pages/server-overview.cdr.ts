// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** What the Server overview reads of the management surface; the health page reads the readiness too. The public readiness is read where the
 * management surface is off. */
export const answers: Answer[] = [
    get('/management/health', fixture('management-health.json')),
    get('/management/info', fixture('management-info.json')),
    get('/health/readiness', fixture('health-readiness.json')),
];

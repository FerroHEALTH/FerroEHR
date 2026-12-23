// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, fixture, type Answer } from '../answer.ts';

/** The run of the query the AQL editor's screen writes. */
export const answers: Answer[] = [
    aql('the AQL editor writes', (q) => q.startsWith('SELECT e/ehr_id/value AS ehr'), fixture('aql-run.json')),
];

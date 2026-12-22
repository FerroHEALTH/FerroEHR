// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, put, type Answer } from '../answer.ts';

/** An EHR's status, below the root. */
const EHR_STATUS = /openehr\/v1\/ehr\/[0-9a-f-]+\/ehr_status/;

/** A record's status, its versions and a next version. */
export const answers: Answer[] = [
    get(EHR_STATUS, fixture('ehr-status.json')),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history/, fixture('ehr-status-history.json')),
    put(EHR_STATUS, done),
];

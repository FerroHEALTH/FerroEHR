// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, json, put, type Answer } from '../answer.ts';

/** An EHR's status, below the root. */
const EHR_STATUS = /openehr\/v1\/ehr\/([0-9a-f-]+)\/ehr_status/;

/** An invented record the stub refuses the user, as a CDR does without a care relationship. */
const REFUSED_EHR = 'a91c03e4-2d7f-4e1a-b6c5-8f0d9e3a1177';

/** A record's status, its versions and a next version. */
export const answers: Answer[] = [
    // Every page of a record asks for the status first, so a refusal here refuses the record.
    get(EHR_STATUS, ({ parts }) =>
        parts[0] === REFUSED_EHR
            ? json(
                  {
                      title: 'Forbidden',
                      status: 403,
                      detail: 'access denied: refused-no-care-relationship',
                      refusal: 'refused-no-care-relationship',
                  },
                  403,
              )
            : fixture('ehr-status.json'),
    ),
    get(/openehr\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_status\/revision_history/, fixture('ehr-status-history.json')),
    put(EHR_STATUS, done),
];

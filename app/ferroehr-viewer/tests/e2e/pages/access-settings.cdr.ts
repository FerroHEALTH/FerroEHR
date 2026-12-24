// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { done, fixture, get, put, read, versionIn, type Answer } from '../answer.ts';

/** An EHR's access settings, below the root. */
const EHR_ACCESS = /extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access/;

/** A record's access settings, their versions and a next version. */
export const answers: Answer[] = [
    get(EHR_ACCESS, fixture('ehr-access.json')),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/revision_history/, fixture('ehr-access-history.json')),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/version\/.+/, () =>
        versionIn('532', read('ehr-access.json')),
    ),
    put(EHR_ACCESS, done),
];

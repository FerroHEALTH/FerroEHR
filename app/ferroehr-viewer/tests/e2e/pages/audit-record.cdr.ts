// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { fixture, get, type Answer } from '../answer.ts';

/** The FHIR R4 read of one audit record. */
export const answers: Answer[] = [
    get(/fhir\/r4\/AuditEvent\/[A-Za-z0-9.-]+/, { ...fixture('audit-event.json'), type: 'application/fhir+json' }),
];

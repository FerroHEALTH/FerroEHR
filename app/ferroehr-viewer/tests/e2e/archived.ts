// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// The invented archived records: every list the CDR answers of one is empty, since AQL reads no
// archived content. No specification governs archiving: our own test design.

/** Since when both are archived. */
export const ARCHIVED_SINCE = '2026-12-10T08:30:00Z';

/** An archived record whose patient-list row the user may read. */
export const ARCHIVED_EHR = 'c4a1e0d2-7b3f-4c5e-8a9d-2f6b1c0e7711';

/** An archived record to a user the CDR refuses the patient list, as it does one without the admin role. */
export const ARCHIVED_UNLISTED_EHR = 'c4a1e0d2-7b3f-4c5e-8a9d-2f6b1c0e7722';

/** Whether the record `ehrId` is one of the two. */
export function isArchived(ehrId: string | undefined): boolean {
    return ehrId === ARCHIVED_EHR || ehrId === ARCHIVED_UNLISTED_EHR;
}

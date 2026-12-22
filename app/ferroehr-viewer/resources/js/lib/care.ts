// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { recordHref } from '@/lib/ehr';
import { csrfToken } from '@/lib/session';
import type { CareRole, Failure, PartyRow } from '@/types/view';

/** A read whose answer never came, or was no answer of this viewer's. */
const unread: Failure = { kind: 'unreachable', status: null };

/** What a care dialog's search looks for (`handlers::care_offers::Sought`). */
export type Sought = 'carer' | 'provider';

/** The parties `term` finds for the record `ehrId`; the term travels in the body. */
export async function searchParties(
    ehrId: string,
    sought: Sought,
    term: string,
): Promise<{ parties: PartyRow[]; failure: Failure | null }> {
    try {
        const answer = await fetch(`${recordHref(ehrId, 'care')}/offers`, {
            method: 'POST',
            credentials: 'same-origin',
            headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: new URLSearchParams({ q: term, sought }),
        });
        if (!answer.ok) return { parties: [], failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as { parties: PartyRow[]; failure: Failure | null };
    } catch {
        return { parties: [], failure: unread };
    }
}

/** The care roles a relationship may take, as the CDR's terminology server lists them. */
export async function readCareRoles(): Promise<{ roles: CareRole[]; failure: Failure | null }> {
    try {
        const answer = await fetch('/care-roles', {
            credentials: 'same-origin',
            headers: { Accept: 'application/json' },
        });
        if (!answer.ok) return { roles: [], failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as { roles: CareRole[]; failure: Failure | null };
    } catch {
        return { roles: [], failure: unread };
    }
}

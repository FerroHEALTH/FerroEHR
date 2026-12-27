// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { CareRoles } from '@/components/CareRoleField';
import { recordHref } from '@/lib/ehr';
import { offersAt, type Offers } from '@/lib/parties';
import type { Failure } from '@/types/view';

/** A read whose answer never came, or was no answer of this viewer's. */
const unread: Failure = { kind: 'unreachable', status: null };

/** What a care dialog's search looks for (`handlers::care_offers::Sought`). */
export type Sought = 'carer' | 'provider';

/** The parties `term` finds for the record `ehrId`; the term travels in the body. */
export function searchParties(ehrId: string, sought: Sought, term: string): Promise<Offers> {
    return offersAt(`${recordHref(ehrId, 'care')}/offers`, { q: term, sought });
}

/** The care roles a relationship may take, as the site's terminology server lists them. */
export async function readCareRoles(): Promise<CareRoles> {
    try {
        const answer = await fetch('/care-roles', {
            credentials: 'same-origin',
            headers: { Accept: 'application/json' },
        });
        if (!answer.ok) return { roles: [], set: null, failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as CareRoles;
    } catch {
        return { roles: [], set: null, failure: unread };
    }
}

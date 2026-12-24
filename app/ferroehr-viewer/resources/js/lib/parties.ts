// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Failure, PartyRow } from '@/types/view';

/** The parties a search found, or how it failed (`handlers::party_offers::Offers`). */
export type Offers = { parties: PartyRow[]; failure: Failure | null };

/** What a form looks for (`handlers::party_offers::Sought`): who performs a role, an organisation, a person, what a person is a member of, or any party. */
export type Sought = 'actor' | 'organisation' | 'person' | 'team' | 'party';

/** The parties the search at `path` finds for `query`; the term travels in the body. */
export async function offersAt(path: string, query: Record<string, string>): Promise<Offers> {
    try {
        const answer = await fetch(path, {
            method: 'POST',
            credentials: 'same-origin',
            headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: new URLSearchParams(query),
        });
        if (!answer.ok) return { parties: [], failure: { kind: 'refused', status: answer.status } };
        return (await answer.json()) as Offers;
    } catch {
        return { parties: [], failure: { kind: 'unreachable', status: null } };
    }
}

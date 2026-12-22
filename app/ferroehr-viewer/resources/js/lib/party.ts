// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Part, PartyChoice } from '@/types/view';

/** The address of the party `uid`, or of one of its tabs. */
export function partyHref(uid: string, tab?: 'details' | 'edit'): string {
    return tab ? `/parties/${uid}/${tab}` : `/parties/${uid}`;
}

/** The whole identifier of the person `uid`, which the viewer reads from the CDR and the CDR logs. */
export async function revealIdentifier(uid: string): Promise<string | null> {
    const answer = await fetch(`/parties/${uid}/identifier`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
    });
    if (!answer.ok) return null;
    const body = (await answer.json()) as { identifier: string | null };
    return body.identifier;
}

/** The relationship names the dialog suggests. They are stored as written, so they are data and not words. */
export const RELATIONSHIPS = ['Part of', 'Member', 'Employed by', 'Consults', 'Orders from'] as const;

/** The first parties `term` finds, which the CDR logs, or a failure when the viewer did not answer. */
export async function findParties(term: string, signal: AbortSignal): Promise<Part<PartyChoice[]>> {
    const unanswered: Part<PartyChoice[]> = { state: 'failed', failure: { kind: 'unreachable', status: null } };
    try {
        const answer = await fetch('/parties/choices', {
            method: 'POST',
            credentials: 'same-origin',
            signal,
            headers: { Accept: 'application/json', 'Content-Type': 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: JSON.stringify({ q: term }),
        });
        return answer.ok ? ((await answer.json()) as Part<PartyChoice[]>) : unanswered;
    } catch {
        // An aborted search is replaced by the next one, which draws its own answer.
        return unanswered;
    }
}

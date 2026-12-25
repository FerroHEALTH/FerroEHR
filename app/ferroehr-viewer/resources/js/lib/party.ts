// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';

/** The address of the party `uid`, or of one of its tabs or actions. */
export function partyHref(uid: string, tab?: 'relationships' | 'edit' | 'archive' | 'binding-key'): string {
    return tab ? `/parties/${uid}/${tab}` : `/parties/${uid}`;
}

/** The address of the role `uid` with what it grants, under which conditions and until when. */
export function grantHref(uid: string): string {
    return `/access-policy/grants/${uid}`;
}

/** The address of the membership `uid`. */
export function membershipHref(uid: string): string {
    return `/memberships/${uid}`;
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
export const RELATIONSHIPS = ['Part of', 'Employed by', 'Consults', 'Orders from'] as const;

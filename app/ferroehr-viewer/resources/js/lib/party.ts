// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';

/** The address of the party `uid`, or of one of its tabs or actions. */
export function partyHref(uid: string, tab?: 'relationships' | 'edit' | 'archive' | 'binding-key'): string {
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

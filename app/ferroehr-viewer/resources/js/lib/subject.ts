// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';

/** The subject id as the CDR masks it, its masked characters drawn as one run of dots. */
export function maskedSubject(subject: string): string {
    return subject.replace(/^\*+/, '•••• ');
}

/** The whole subject id of `ehrId`, which the viewer reads from the EHR's status and the CDR logs. */
export async function revealSubject(ehrId: string): Promise<string | null> {
    const answer = await fetch(`/patients/${ehrId}/subject`, {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
    });
    if (!answer.ok) return null;
    const body = (await answer.json()) as { subject: string | null };
    return body.subject;
}

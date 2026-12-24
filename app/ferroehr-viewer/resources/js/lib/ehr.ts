// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { toast } from '@ferrohealth/ui';

import { csrfToken } from '@/lib/session';
import type { Failure, Part, PatientRow } from '@/types/view';

/** The address of a record's page `view` (the summary when absent); the path holds the EHR id alone. */
export function recordHref(ehrId: string, view?: string): string {
    return view ? `/patients/${ehrId}/${view}` : `/patients/${ehrId}`;
}

/** Since when `record` is archived, null when it is not or its head was refused. */
export function archivedSince(record: Part<PatientRow>): string | null {
    return record.state === 'read' ? record.value.archivedAt : null;
}

/** Puts `ehrId` on the clipboard and says so with `copied`. */
export function copyEhrId(ehrId: string, copied: string): void {
    void navigator.clipboard.writeText(ehrId).then(() => toast(copied));
}

/** The address of the version `uid` of a composition of the record `ehrId`. */
export function compositionHref(ehrId: string, uid: string): string {
    return `${recordHref(ehrId, 'compositions')}/${encodeURIComponent(uid).replaceAll('%3A', ':')}`;
}

/**
 * Saves the record `ehrId` as the EHR Extract the CDR exports, a JSON file named by the EHR id, and
 * answers how the read failed when it did.
 */
export async function saveExtract(ehrId: string): Promise<Failure | null> {
    try {
        const answer = await fetch(recordHref(ehrId, 'extract'), { headers: { accept: 'application/json' } });
        const { text, failure } = (await answer.json()) as { text: string | null; failure: Failure | null };
        if (text === null) return failure ?? { kind: 'unreadable', status: null };
        const link = document.createElement('a');
        link.href = URL.createObjectURL(new Blob([text], { type: 'application/json' }));
        link.download = `ehr-extract-${ehrId}.json`;
        link.click();
        URL.revokeObjectURL(link.href);
        return null;
    } catch {
        return { kind: 'unreadable', status: null };
    }
}

/** How many compositions the record `ehrId` holds, null when the CDR does not say. */
export async function ehrSize(ehrId: string): Promise<number | null> {
    try {
        const answer = await fetch(recordHref(ehrId, 'size'), {
            method: 'POST',
            credentials: 'same-origin',
            headers: { accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
        });
        if (!answer.ok) return null;
        return ((await answer.json()) as { compositions: number | null }).compositions;
    } catch {
        return null;
    }
}

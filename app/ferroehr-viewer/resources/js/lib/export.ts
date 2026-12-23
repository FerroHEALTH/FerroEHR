// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { csrfToken } from '@/lib/session';
import type { Failure } from '@/types/view';

/** The kinds of file a result is written as (`handlers::export::Format`). */
export type Format = 'csv' | 'json';

/** A run to export: where it is asked for and what ran, which a page keeps from the run itself. */
export type Exported = { action: string; run: Record<string, unknown> };

/** The file name `disposition` gives, or null when it gives none. */
export function fileName(disposition: string | null): string | null {
    return /filename="([^"/\\]+)"/.exec(disposition ?? '')?.[1] ?? null;
}

/** Downloads the whole result of `exported` as `format`; a refusal is answered, never kept as a file. */
export async function download({ action, run }: Exported, format: Format): Promise<Failure | null> {
    let answer: Response;
    try {
        answer = await fetch(action, {
            method: 'POST',
            credentials: 'same-origin',
            cache: 'no-store',
            headers: { Accept: 'application/json', 'Content-Type': 'application/json', 'X-CSRF-TOKEN': csrfToken() },
            body: JSON.stringify({ ...run, format }),
        });
    } catch {
        return { kind: 'unreachable', status: null };
    }
    const name = fileName(answer.headers.get('content-disposition'));
    if (!answer.ok || name === null) {
        const failure = (await answer.json().catch(() => null)) as Partial<Failure> | null;
        return failure?.kind
            ? { kind: failure.kind, status: failure.status ?? null }
            : { kind: 'refused', status: answer.status };
    }
    const held = URL.createObjectURL(await answer.blob());
    const link = document.createElement('a');
    link.href = held;
    link.download = name;
    link.click();
    // The browser reads the file after the click returned.
    setTimeout(() => URL.revokeObjectURL(held), 60_000);
    return null;
}

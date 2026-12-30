// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/** The failure a refused form's `cdr` error names: its kind, then `:` and the status (`cdr::Failure`'s `Display`). */
export function failureOf(code: string): Failure {
    const [kind, status] = code.split(':');
    const known: Failure['kind'][] = ['forbidden', 'refused', 'unreachable', 'unreadable'];
    return {
        kind: known.find((candidate) => candidate === kind) ?? 'refused',
        status: status === undefined ? null : Number(status),
    };
}

/**
 * The words for a write that failed: a refusal, or a write the CDR did not confirm. A `5xx`, a lost connection and an
 * answer the viewer cannot read all leave open whether the CDR committed it.
 */
export function writeWords({ kind, status }: Failure): string {
    const answered = status !== null && status < 500;
    return answered ? `${kind}Write` : 'unconfirmedWrite';
}

/**
 * A write the CDR refused, in words, with its status where the CDR answered one, and what that status
 * means for this write when `explain` names it, or `where` what the CDR refused stands.
 */
export function RefusalAlert({
    code,
    explain,
    where,
}: Readonly<{ code: string | undefined; explain?: Record<string, string>; where?: string }>) {
    const t = useViewerMessages().failure;
    if (code === undefined) return null;
    const failure = failureOf(code);
    const known = failure.status === null ? undefined : explain?.[String(failure.status)];
    const meaning = where === undefined ? known : fill(t.refusedAt ?? '', { where });
    return (
        <Alert variant="destructive">
            <AlertTitle>{t[writeWords(failure)]}</AlertTitle>
            {failure.status === null ? null : (
                <AlertDescription>
                    {fill(t.status ?? '', { status: failure.status })}
                    {meaning ? <p>{meaning}</p> : null}
                </AlertDescription>
            )}
        </Alert>
    );
}

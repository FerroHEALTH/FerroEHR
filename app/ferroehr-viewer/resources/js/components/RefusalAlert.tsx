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

/** A write the CDR refused, in words, with its status where the CDR answered one. */
export function RefusalAlert({ code }: Readonly<{ code: string | undefined }>) {
    const t = useViewerMessages().failure;
    if (code === undefined) return null;
    const failure = failureOf(code);
    return (
        <Alert variant="destructive">
            <AlertTitle>{t[`${failure.kind}Write`]}</AlertTitle>
            {failure.status === null ? null : (
                <AlertDescription>{fill(t.status ?? '', { status: failure.status })}</AlertDescription>
            )}
        </Alert>
    );
}

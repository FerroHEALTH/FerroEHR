// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ErrorState } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/**
 * A read of the CDR that failed, in words, with its status where the CDR answered one. A refusal of the
 * user offers no Retry, which would end in the same answer.
 */
export function FailureNote({
    failure,
    explain,
}: Readonly<{
    failure: Failure;
    /** What a status means on this page, by its number. */
    explain?: Record<string, string>;
}>) {
    const t = useViewerMessages().failure;
    const status = failure.status === null ? undefined : fill(t.status ?? '', { status: failure.status });
    return (
        <ErrorState
            status={failure.status ?? undefined}
            title={t[failure.kind] ?? ''}
            description={explain?.[String(failure.status)] ?? status}
            onRetry={failure.kind === 'forbidden' ? undefined : () => router.reload()}
        />
    );
}

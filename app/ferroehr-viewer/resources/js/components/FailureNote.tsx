// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ErrorState } from '@ferrohealth/ui';
import { router } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Failure } from '@/types/view';

/** A read of the CDR that failed, in words, with its status where the CDR answered one. */
export function FailureNote({ failure }: Readonly<{ failure: Failure }>) {
    const t = useViewerMessages().failure;
    return (
        <ErrorState
            status={failure.status ?? undefined}
            title={t[failure.kind] ?? ''}
            description={failure.status === null ? undefined : fill(t.status ?? '', { status: failure.status })}
            onRetry={() => router.reload()}
        />
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ForbiddenPage } from '@ferrohealth/ui';
import { Head, usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';

/**
 * The page in place of a record the CDR refused the user (`http::middleware::readable_record`): why, by
 * the refusal's code, and that nothing of the record is shown. It draws no part of the record.
 */
export default function RecordRefused({ refusal }: Readonly<{ ehrId: string; refusal: string | null }>) {
    const t = useViewerMessages().refused;
    const { requestId } = usePage().props;
    const reason = refusal === null ? undefined : t.reasons[refusal];
    return (
        <>
            <Head title={t.title} />
            <ForbiddenPage
                title={t.title}
                description={[reason, t.line, refusal === null ? null : fill(t.code, { code: refusal })]
                    .filter(Boolean)
                    .join(' ')}
                requestId={requestId ?? undefined}
                at={new Date().toISOString()}
                back={{ label: t.back, href: '/patients' }}
            />
        </>
    );
}

RecordRefused.layout = (): FrameProps => ({
    crumbs: [{ nav: 'patients', href: '/patients' }, { nav: 'record' }],
});

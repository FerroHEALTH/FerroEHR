// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { SessionExpiredPage } from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import { useEffect } from 'react';

import { useViewerMessages } from '@/lang';
import { useAuthFrame } from '@/lib/auth';
import { keepPage } from '@/lib/return';

/** The page a request whose session ended lands on. */
export default function SessionExpired() {
    useEffect(keepPage, []);
    const t = useViewerMessages();
    return (
        <>
            <Head title={t.product} />
            <SessionExpiredPage {...useAuthFrame()} line={t.expiredLine} signInHref="/sign-in" />
        </>
    );
}

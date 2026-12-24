// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { SignedOutPage } from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';
import { useEffect } from 'react';

import { useViewerMessages } from '@/lang';
import { useAuthFrame } from '@/lib/auth';
import { forgetPage } from '@/lib/return';

/** The page a sign-out lands on. */
export default function SignedOut() {
    useEffect(forgetPage, []);
    const t = useViewerMessages();
    return (
        <>
            <Head title={t.product} />
            <SignedOutPage {...useAuthFrame()} line={t.signedOutLine} signInHref="/sign-in" />
        </>
    );
}

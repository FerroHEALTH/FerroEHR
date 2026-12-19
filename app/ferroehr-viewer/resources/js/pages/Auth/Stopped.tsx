// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { SignInStoppedPage, type SignInStop } from '@ferrohealth/ui';
import { Head } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { useAuthFrame } from '@/lib/auth';

/** A sign-in `ferrohealth-session` stopped: why, and whether trying again can help. */
export default function Stopped({ code, retry }: Readonly<{ code: SignInStop; retry: boolean }>) {
    const t = useViewerMessages();
    return (
        <>
            <Head title={t.product} />
            <SignInStoppedPage {...useAuthFrame()} code={code} retry={retry} signInHref="/sign-in" />
        </>
    );
}

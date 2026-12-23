// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { buttonVariants, NoticeBand } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { counted } from '@/lib/format';
import type { Sandbox } from '@/types/view';

/**
 * The words of FerroUI's notice band for a `sandbox` CDR: the rule that it holds no real patient
 * data, and the count of the production safeguards it reports as open where the user may read it,
 * with Review to the Server overview that names them. No specification governs the band: our own
 * design.
 */
export function SandboxBand({ sandbox, locale }: Readonly<{ sandbox: Sandbox; locale: string }>) {
    const t = useViewerMessages().sandbox;
    const number = new Intl.NumberFormat(locale);
    return (
        <NoticeBand
            lead={t.title}
            action={
                sandbox.open === null ? undefined : (
                    <Link href="/server" className={buttonVariants({ variant: 'outline', size: 'sm' })}>
                        {t.review}
                    </Link>
                )
            }
        >
            {sandbox.open === null ? null : `${counted(locale, sandbox.open, t.open, number.format(sandbox.open))} `}
            {t.rule}
        </NoticeBand>
    );
}

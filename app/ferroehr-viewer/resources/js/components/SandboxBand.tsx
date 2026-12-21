// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, buttonVariants } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';
import { TriangleAlertIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';
import { counted } from '@/lib/format';
import type { Sandbox } from '@/types/view';

/**
 * The band a `sandbox` CDR raises above every signed-in page: the rule that it holds no real
 * patient data, and the count of the production safeguards it reports as open where the user may
 * read it, with Review to the Server overview that names them. No specification governs the band:
 * our own design.
 */
export function SandboxBand({ sandbox, locale }: Readonly<{ sandbox: Sandbox; locale: string }>) {
    const t = useViewerMessages().sandbox;
    const number = new Intl.NumberFormat(locale);
    return (
        <Alert>
            <TriangleAlertIcon aria-hidden="true" />
            <AlertDescription className="flex flex-wrap items-center gap-3 text-foreground">
                <p className="mr-auto">
                    <span className="font-medium">{t.title}</span>{' '}
                    {sandbox.open === null
                        ? null
                        : `${counted(locale, sandbox.open, t.open, number.format(sandbox.open))} `}
                    {t.rule}
                </p>
                {sandbox.open === null ? null : (
                    <Link href="/server" className={buttonVariants({ variant: 'outline', size: 'sm' })}>
                        {t.review}
                    </Link>
                )}
            </AlertDescription>
        </Alert>
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, Button, useFormat } from '@ferrohealth/ui';
import { router, usePage } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';

/**
 * That the user opened this record on a reason they stated, until when, and the way to end it; nothing
 * for a record they opened without one. It never shows the reason, which stays on the server.
 */
export function ReasonHolds({ ehrId }: Readonly<{ ehrId: string }>) {
    const t = useViewerMessages().record;
    const purposes = useViewerMessages().refused.purposes;
    const { moment } = useFormat();
    const { justification } = usePage().props;
    if (!justification) return null;
    return (
        <Alert>
            <AlertTitle>
                {fill(t.holds, { until: moment(new Date(justification.ends * 1000).toISOString()) })}
            </AlertTitle>
            <AlertDescription className="flex flex-wrap items-center justify-between gap-2">
                <span>{fill(t.holdsLine, { purpose: purposes[justification.purpose] ?? justification.purpose })}</span>
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    onClick={() => router.delete(`${recordHref(ehrId)}/justification`)}
                >
                    {t.holdsEnd}
                </Button>
            </AlertDescription>
        </Alert>
    );
}

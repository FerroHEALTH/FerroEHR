// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat } from '@ferrohealth/ui';
import { Link } from '@inertiajs/react';
import { FilesIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { OtherRecord } from '@/types/view';

/**
 * Says, on every page of a record, that the same patient has another one, and opens it. Where the
 * CDR does not tell of an archived one (`untold`), it says that too, and otherwise nothing.
 */
export function OtherRecordsNote({ others, untold }: Readonly<{ others: OtherRecord[]; untold: boolean }>) {
    const t = useViewerMessages().record;
    const { date } = useFormat();
    if (others.length === 0) return untold ? <p className="text-muted-foreground text-sm">{t.othersUntold}</p> : null;
    return (
        <Alert>
            <FilesIcon aria-hidden="true" />
            <AlertTitle>{t.others}</AlertTitle>
            <AlertDescription className="flex flex-wrap gap-x-4 gap-y-1">
                <span>{t.othersLine}</span>
                {others.map(({ ehrId, created }) => (
                    <Link key={ehrId} href={recordHref(ehrId)} className="underline underline-offset-4">
                        {fill(t.openOther, { date: date(created), ehr: ehrId.slice(0, 8) })}
                    </Link>
                ))}
                {untold ? <span>{t.othersUntold}</span> : null}
            </AlertDescription>
        </Alert>
    );
}

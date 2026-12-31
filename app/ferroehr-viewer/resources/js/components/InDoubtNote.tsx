// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/**
 * Says, on every page of the record, that nobody knows whether another record is this patient's
 * too, so that what is missing here is not taken for never done.
 */
export function InDoubtNote({ since }: Readonly<{ since: string }>) {
    const t = useViewerMessages().record;
    const { date } = useFormat();
    return (
        <Alert variant="destructive">
            <AlertTitle>{fill(t.inDoubt, { since: date(since) })}</AlertTitle>
            <AlertDescription>
                <p>{t.inDoubtLine}</p>
            </AlertDescription>
        </Alert>
    );
}

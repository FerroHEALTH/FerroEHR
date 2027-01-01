// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/**
 * Says, on every page of the record, that some documents can be another patient's, so that what is
 * missing is not taken for never done and what stands here not for this patient's.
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

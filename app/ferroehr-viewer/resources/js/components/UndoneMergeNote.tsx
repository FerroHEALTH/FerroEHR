// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, useFormat } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/**
 * Says, on every page of the record, that it was joined with another patient's and that nobody has
 * decided yet whose the documents of that time are.
 */
export function UndoneMergeNote({ since }: Readonly<{ since: string }>) {
    const t = useViewerMessages().record;
    const { moment } = useFormat();
    return (
        <Alert variant="destructive">
            <AlertTitle>{fill(t.undoneMerge, { since: moment(since) })}</AlertTitle>
            <AlertDescription>
                <p>{t.undoneMergeLine}</p>
            </AlertDescription>
        </Alert>
    );
}

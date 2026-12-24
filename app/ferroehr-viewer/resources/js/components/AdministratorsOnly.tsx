// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';

/**
 * In place of what the CDR answers to an administrator alone, on a page a user opened by its address.
 * The words are the same on every record.
 */
export function AdministratorsOnly() {
    const t = useViewerMessages().reach;
    return (
        <Alert>
            <AlertTitle>{t.administrators}</AlertTitle>
            <AlertDescription>{t.administratorsLine}</AlertDescription>
        </Alert>
    );
}

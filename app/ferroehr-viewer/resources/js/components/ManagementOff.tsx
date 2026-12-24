// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';
import { InfoIcon } from 'lucide-react';

import { useViewerMessages } from '@/lang';

/**
 * What stands where the CDR has management endpoints switched off: that it is a setting, and the lines
 * of the CDR's configuration that open them. `endpoints` are the settings' names, none draws nothing.
 */
export function ManagementOff({ endpoints }: Readonly<{ endpoints: string[] }>) {
    const t = useViewerMessages().managementOff;
    if (endpoints.length === 0) {
        return null;
    }
    const lines = [
        '[management]',
        'enabled = true',
        '',
        '[management.endpoints]',
        ...endpoints.map((endpoint) => `${endpoint} = "admin_only"`),
    ];
    return (
        <Alert>
            <InfoIcon aria-hidden="true" />
            <AlertTitle>{t.title}</AlertTitle>
            <AlertDescription className="flex flex-col gap-3">
                <p>{t.line}</p>
                <pre className="bg-muted text-foreground w-full overflow-x-auto rounded-md px-3 py-2 font-mono text-xs">
                    {lines.join('\n')}
                </pre>
                <p>{t.elsewhere}</p>
            </AlertDescription>
        </Alert>
    );
}

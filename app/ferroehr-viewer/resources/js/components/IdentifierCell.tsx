// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/** An identifier in a table's cell, its namespace or issuer muted beneath it on one line, cut when it is long. */
export function IdentifierCell({ namespace, children }: Readonly<{ namespace: string | null; children: ReactNode }>) {
    return (
        <span className="flex flex-col items-start gap-0.5">
            {children}
            {namespace ? (
                <span className="text-muted-foreground max-w-48 truncate text-xs" title={namespace}>
                    {namespace}
                </span>
            ) : null}
        </span>
    );
}

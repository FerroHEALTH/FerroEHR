// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/** An identifier in a table's cell, its namespace or issuer muted beneath it. */
export function IdentifierCell({ namespace, children }: Readonly<{ namespace: string | null; children: ReactNode }>) {
    return (
        <span className="flex flex-col items-start gap-0.5">
            {children}
            {namespace ? <span className="text-muted-foreground text-xs">{namespace}</span> : null}
        </span>
    );
}

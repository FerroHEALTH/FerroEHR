// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/**
 * An identifier in a table's cell, its namespace or issuer muted beneath it on one line, cut when it is
 * long. On a phone, where the table writes its cells in one running line, the namespace follows the
 * identifier.
 */
export function IdentifierCell({ namespace, children }: Readonly<{ namespace: string | null; children: ReactNode }>) {
    return (
        <span className="sm:flex sm:flex-col sm:items-start sm:gap-0.5">
            {children}{' '}
            {namespace ? (
                <span
                    className="text-muted-foreground text-xs sm:max-w-24 sm:truncate min-[87.5rem]:max-w-36"
                    title={namespace}
                >
                    {namespace}
                </span>
            ) : null}
        </span>
    );
}

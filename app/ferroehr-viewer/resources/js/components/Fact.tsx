// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/** A term and its value, one row of a card's `<dl>`. */
export function Fact({ term, children }: Readonly<{ term: string; children: ReactNode }>) {
    return (
        <div className="grid grid-cols-[minmax(0,8rem)_minmax(0,1fr)] gap-3 sm:grid-cols-[minmax(0,12rem)_minmax(0,1fr)] border-b py-2 text-sm last:border-b-0">
            <dt className="text-muted-foreground">{term}</dt>
            <dd className="min-w-0 break-words">{children}</dd>
        </div>
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/** One fact: what it is and its value. */
export type Fact = { id: string; label: string; value: ReactNode };

/** Facts side by side, each label above its value, in as many columns as fit. */
export function FactGrid({ facts }: Readonly<{ facts: readonly Fact[] }>) {
    return (
        <dl className="grid grid-cols-[repeat(auto-fit,minmax(11rem,1fr))] gap-4">
            {facts.map((fact) => (
                <div key={fact.id} className="flex min-w-0 flex-col gap-0.5">
                    <dt className="text-muted-foreground text-xs">{fact.label}</dt>
                    <dd className="text-sm font-medium break-words">{fact.value}</dd>
                </div>
            ))}
        </dl>
    );
}

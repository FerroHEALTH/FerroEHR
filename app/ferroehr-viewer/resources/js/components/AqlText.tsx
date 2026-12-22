// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type { ReactNode } from 'react';

/**
 * AQL as written, in a pane that scrolls sideways on a long line. The pane takes the keyboard
 * focus so a keyboard can scroll it, `label` names it, and a long line never widens the page.
 */
export function AqlText({ label, children }: Readonly<{ label: string; children: ReactNode }>) {
    return (
        <pre
            role="region"
            aria-label={label}
            // A pane that scrolls is reached by the keyboard (WCAG 2.2, 2.1.1 Keyboard).
            tabIndex={0}
            className="bg-muted focus-visible:ring-ring/50 contain-inline-size overflow-x-auto rounded-md p-4 font-mono text-sm leading-relaxed outline-none focus-visible:ring-[3px]"
        >
            {children}
        </pre>
    );
}

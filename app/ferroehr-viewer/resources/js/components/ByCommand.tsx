// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useReach } from '@/lib/reach';

/**
 * What no page does: `line` says it, and `commands` are the subcommands of the CDR's binary that do it.
 * An administrator alone sees it, as the one who can ask for it.
 */
export function ByCommand({ line, commands }: Readonly<{ line: string; commands: readonly string[] }>) {
    const { administrator } = useReach();
    if (!administrator) return null;
    return (
        <p className="text-muted-foreground text-sm">
            {line}{' '}
            {commands.map((command, at) => (
                <span key={command}>
                    <code className="font-mono text-xs">{command}</code>
                    {at < commands.length - 1 ? ', ' : null}
                </span>
            ))}
        </p>
    );
}

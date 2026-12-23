// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { StatusBadge } from '@ferrohealth/ui';

/** The id the browser read from a definition file, or that it found none; a file the CDR refused has no badge. */
export function ParsedId({
    id,
    refused,
    words,
}: Readonly<{ id: string | null; refused: boolean; words: { noId: string; parsed: string; unparsed: string } }>) {
    return (
        <div className="flex flex-wrap items-center gap-2">
            <code className="mr-auto font-mono text-sm font-medium break-all">{id ?? words.noId}</code>
            {refused ? null : <StatusBadge tone={id ? 'ok' : 'warn'}>{id ? words.parsed : words.unparsed}</StatusBadge>}
        </div>
    );
}

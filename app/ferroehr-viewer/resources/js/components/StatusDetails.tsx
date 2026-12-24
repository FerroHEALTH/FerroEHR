// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useViewerMessages } from '@/lang';
import { useReadingWords } from '@/lib/reading';
import { readStructure } from '@/lib/rm';

/**
 * The `other_details` of a record's status, one line for each element, each unit by its code.
 * `document` is their canonical JSON, `null` when the status has none.
 */
export function StatusDetails({ document }: Readonly<{ document: string | null }>) {
    const none = useViewerMessages().ehrStatus.none;
    const how = useReadingWords({});
    const lines = document === null ? [] : readStructure(document, how);
    if (lines.length === 0) return none;
    return (
        <ul className="flex flex-col gap-1">
            {lines.map((line, at) => (
                // The lines are drawn once in their stored order.
                <li key={at} className="[overflow-wrap:anywhere]">
                    <span className="text-muted-foreground">{line.label}: </span>
                    {[line.value, ...line.notes].join(' · ')}
                </li>
            ))}
        </ul>
    );
}

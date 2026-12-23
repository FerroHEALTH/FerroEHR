// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { useLocale } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { period } from '@/lib/format';
import type { ChangeLine, PolicyChange } from '@/lib/policy';

/**
 * What one version of the access policy changes of another, member by member: each line it takes
 * away and each it adds. An attribute keeps its name in the draft access control package.
 */
export function PolicyChanges({ changes }: Readonly<{ changes: PolicyChange[] }>) {
    const t = useViewerMessages().policyVersions;
    const locale = useLocale();
    const value = (line: ChangeLine) => {
        if (line.value === 'true') return t.yes;
        if (line.value === 'false') return t.no;
        return period(locale, line.value);
    };
    const lines = (change: PolicyChange, side: 'was' | 'now') =>
        change[side].map((line, index) => (
            <li key={`${side}-${index}`} className="flex gap-2">
                <span aria-hidden="true" className="text-muted-foreground w-3 shrink-0 text-center">
                    {side === 'was' ? '−' : '+'}
                </span>
                <span className="min-w-0 break-words">
                    <span className="sr-only">{side === 'was' ? t.removed : t.added} </span>
                    {line.attribute === change.member ? null : (
                        <span className="text-muted-foreground">{line.attribute} </span>
                    )}
                    <span className={side === 'was' ? 'line-through' : 'font-medium'}>{value(line)}</span>
                </span>
            </li>
        ));
    return (
        <ul className="flex flex-col gap-4 text-sm">
            {changes.map((change, index) => (
                <li key={`${change.member}-${index}`} className="flex flex-col gap-1">
                    <span className="font-medium">
                        {t.members[change.member] ?? change.member}
                        {change.item === null ? null : `: ${change.item}`}
                    </span>
                    <ul className="flex flex-col gap-0.5 font-mono text-xs">
                        {lines(change, 'was')}
                        {lines(change, 'now')}
                    </ul>
                    {change.other ? <span className="text-muted-foreground text-xs">{t.other}</span> : null}
                </li>
            ))}
        </ul>
    );
}

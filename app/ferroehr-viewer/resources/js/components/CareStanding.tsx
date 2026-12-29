// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { StatusBadge, type Tone } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';

/** Where a care relationship stands on a day (`views::care::State`). */
export type CareState = 'live' | 'planned' | 'ended' | 'grace' | 'unreadable' | 'uncounted';

/** The episode of care a relationship reaches alone (`views::care::Episode`). */
export type CareEpisode = { issuer: string | null; id: string };

/** The tone each state of a relationship takes. */
const tones: Record<CareState, Tone> = {
    live: 'ok',
    planned: 'info',
    ended: 'neutral',
    grace: 'warn',
    unreadable: 'warn',
    uncounted: 'neutral',
};

/** The state of a care relationship; one in its grace says until when it gives access. */
export function CareStanding({ state, accessUntil }: Readonly<{ state: CareState; accessUntil: string | null }>) {
    const t = useViewerMessages().care;
    const day = useRecorded().day;
    return (
        <span className="inline-flex flex-col items-start gap-1">
            <StatusBadge tone={tones[state]}>{t.states[state] ?? ''}</StatusBadge>
            {accessUntil ? (
                <span className="text-xs max-sm:whitespace-normal">
                    {fill(t.graceUntil, { date: day(accessUntil) })}
                </span>
            ) : null}
        </span>
    );
}

/** The identifier of an episode of care, with who issued it. */
export function Episode({ of }: Readonly<{ of: CareEpisode }>) {
    return (
        <span className="font-mono [overflow-wrap:anywhere]">
            {of.issuer ? `${of.issuer} / ` : ''}
            {of.id}
        </span>
    );
}

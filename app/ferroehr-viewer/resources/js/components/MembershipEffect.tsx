// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useCalendarDay } from '@/lib/period';

/**
 * What a membership does once it is saved, before it is: whose records the member may open and from
 * which day until when. The access policy still decides each access, so the words promise no more.
 */
export function MembershipEffect({
    member,
    team,
    from,
    until,
}: Readonly<{ member: string; team: string; from: string; until: string }>) {
    const t = useViewerMessages().membership;
    const date = useCalendarDay();
    const ends = { member, team, from: from ? date(from) : '', until: until ? date(until) : '' };
    const line =
        from === '' ? (until === '' ? t.effectAlways : t.effectTo) : until === '' ? t.effectFrom : t.effectSpan;
    return (
        <Alert>
            <AlertTitle>{t.effect}</AlertTitle>
            <AlertDescription className="[overflow-wrap:anywhere]">
                <p>{fill(line, ends)}</p>
                <p>{t.effectPolicy}</p>
            </AlertDescription>
        </Alert>
    );
}

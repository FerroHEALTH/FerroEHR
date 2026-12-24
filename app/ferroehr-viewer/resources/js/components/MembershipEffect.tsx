// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle } from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { useRecorded } from '@/lib/use-recorded';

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
    const { day: written } = useRecorded();
    const ends = { member, team, from: from ? written(from) : '', until: until ? written(until) : '' };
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

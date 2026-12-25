// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { useViewerMessages } from '@/lang';
import { grantHref, partyHref } from '@/lib/party';
import type { ListedParty, NamedParty } from '@/types/view';

/** What a role is called: the words of what it grants, else its own name, else its type. */
export function useRoleWords(): (role: NamedParty) => string {
    const { parties: t } = useViewerMessages();
    return (role) =>
        role.grants.length > 0
            ? role.grants.map((code) => t.grants[code] ?? code).join(', ')
            : (role.name ?? role.type ?? t.unnamed);
}

/** A line under a party's name; on a phone it follows the name in the running line. */
function Under({ children }: Readonly<{ children: ReactNode }>) {
    return <span className="text-muted-foreground block text-xs">{children}</span>;
}

/**
 * A party in the list's first cell, so that no two read alike: a role by what it grants or what it is and
 * whose it is, a grant opening the page that lists its scopes and until when it holds, any other party by its own name, or by saying that it has none, with its type beneath.
 */
export function PartyName({ party }: Readonly<{ party: ListedParty }>) {
    const { parties: t, nameUnknown } = useViewerMessages();
    const roleWords = useRoleWords();
    const { performer } = party;
    const untold = party.nameUnknown ? nameUnknown[party.nameUnknown].short : t.unnamed;
    return (
        <>
            <Link
                href={party.grants.length > 0 ? grantHref(party.uid) : partyHref(party.uid)}
                className="inline-flex min-h-6 items-center font-medium hover:underline"
            >
                {party.kind === 'ROLE'
                    ? roleWords(party)
                    : (party.name ?? <span className="text-muted-foreground">{untold}</span>)}
            </Link>
            {party.kind !== 'ROLE' ? (
                party.type ? (
                    <Under>{party.type}</Under>
                ) : null
            ) : performer ? (
                <Under>
                    {t.of}{' '}
                    <Link href={partyHref(performer.uid)} className="inline-flex min-h-6 items-center hover:underline">
                        {performer.name ?? performer.identifier?.id ?? performer.type ?? t.unnamed}
                    </Link>
                </Under>
            ) : (
                <Under>{t.holderHidden}</Under>
            )}
            {party.archived ? <Under>{t.archived}</Under> : null}
        </>
    );
}

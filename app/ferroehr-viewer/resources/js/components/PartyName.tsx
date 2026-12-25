// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Link } from '@inertiajs/react';
import type { ReactNode } from 'react';

import { useViewerMessages } from '@/lang';
import { grantHref, partyHref } from '@/lib/party';
import type { ListedParty, NamedParty } from '@/types/view';

/** What a party is called: a role by the words of what it grants, else its own name, or that it shows none; a role without a name by its type. */
export function usePartyWords(): (party: NamedParty) => string {
    const { parties: t, nameUnknown } = useViewerMessages();
    return (party) => {
        if (party.grants.length > 0) return party.grants.map((code) => t.grants[code] ?? code).join(', ');
        const untold = party.nameUnknown ? nameUnknown[party.nameUnknown].short : t.unnamed;
        return party.name ?? (party.kind === 'ROLE' ? (party.type ?? untold) : untold);
    };
}

/** Whose role a role is, or that the reader may not see it. */
export function Holder({ performer }: Readonly<{ performer: NamedParty | null }>) {
    const { parties: t } = useViewerMessages();
    if (!performer) return t.holderHidden;
    return (
        <>
            {t.of}{' '}
            <Link href={partyHref(performer.uid)} className="py-1 leading-6 hover:underline">
                {performer.name ?? performer.identifier?.id ?? performer.type ?? t.unnamed}
            </Link>
        </>
    );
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
    const { parties: t } = useViewerMessages();
    const words = usePartyWords();
    const shown = words(party);
    return (
        <>
            <Link
                href={party.grants.length > 0 ? grantHref(party.uid) : partyHref(party.uid)}
                className="inline-flex min-h-6 items-center font-medium hover:underline"
            >
                {party.name === null && party.kind !== 'ROLE' ? (
                    <span className="text-muted-foreground">{shown}</span>
                ) : (
                    shown
                )}
            </Link>
            {party.kind === 'ROLE' ? (
                <Under>
                    <Holder performer={party.performer} />
                </Under>
            ) : party.type ? (
                <Under>{party.type}</Under>
            ) : null}
            {party.archived ? <Under>{t.archived}</Under> : null}
        </>
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button } from '@ferrohealth/ui';
import { XIcon } from 'lucide-react';

import { PartyPicker } from '@/components/PartyPicker';
import { useViewerMessages } from '@/lang';
import type { DirectiveParty } from '@/lib/directive';
import { fill } from '@/lib/format';
import { offersAt } from '@/lib/parties';

/** The parties a directive names or leaves out, each added with the party search. The term travels in the body. */
export function DirectiveParties({
    id,
    label,
    line,
    parties,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    line: string;
    parties: DirectiveParty[];
    onChange: (parties: DirectiveParty[]) => void;
}>) {
    const messages = useViewerMessages();
    const t = messages.directive;
    return (
        <div className="flex flex-col gap-2">
            <PartyPicker
                id={id}
                label={label}
                line={line}
                placeholder={t.searchParty}
                error={undefined}
                chosen={null}
                search={(term) => offersAt('/parties/offers', { q: term, sought: 'actor' })}
                onChoose={(party) => {
                    if (party.kind === null || parties.some((one) => one.uid === party.uid)) return;
                    onChange([
                        ...parties,
                        { uid: party.uid, kind: party.kind, name: party.name ?? messages.partyPicker.unnamed },
                    ]);
                }}
            />
            {parties.length === 0 ? null : (
                <ul className="flex flex-wrap gap-2" aria-label={label}>
                    {parties.map((party) => (
                        <li
                            key={party.uid}
                            className="flex items-center gap-1 rounded-md border py-0.5 pr-0.5 pl-2 text-sm"
                        >
                            <span className="[overflow-wrap:anywhere]">{party.name}</span>
                            <Button
                                type="button"
                                variant="ghost"
                                size="icon-sm"
                                aria-label={fill(t.dropParty, { name: party.name })}
                                onClick={() => onChange(parties.filter((one) => one.uid !== party.uid))}
                            >
                                <XIcon aria-hidden="true" />
                            </Button>
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}

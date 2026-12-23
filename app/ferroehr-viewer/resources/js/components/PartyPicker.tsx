// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Button, Field, FieldDescription, FieldError, FieldLabel, Input } from '@ferrohealth/ui';
import { SearchIcon, XIcon } from 'lucide-react';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Offers } from '@/lib/parties';
import type { PartyRow } from '@/types/view';

/** How a party is told from another: its name, its kind, its roles and its identifier. */
function useDescription(): (party: PartyRow) => string {
    const messages = useViewerMessages();
    return (party) => {
        const identifier = party.identifier ?? (party.identifierLast ? `•••• ${party.identifierLast}` : null);
        const kind = party.kind ? messages.parties.kinds[party.kind] : null;
        return [party.name ?? messages.partyPicker.unnamed, kind, ...party.roles, identifier]
            .filter((part) => part !== null)
            .join(' · ');
    };
}

/**
 * A search over the CDR's parties by a part of a name or a whole identifier, and the one chosen from
 * what it found. The chosen one stands until another is chosen, so a search alone changes nothing.
 */
export function PartyPicker({
    id,
    label,
    line,
    placeholder,
    error,
    chosen,
    search,
    onChoose,
    onClear,
}: Readonly<{
    id: string;
    label: string;
    /** What to know before anything is chosen. */
    line?: string;
    placeholder: string;
    error: string | undefined;
    /** The party chosen, or the name of the one a stored party has. */
    chosen: PartyRow | string | null;
    /** The parties a term finds. */
    search: (term: string) => Promise<Offers>;
    onChoose: (party: PartyRow) => void;
    /** Takes the choice away, where none is a choice. */
    onClear?: () => void;
}>) {
    const t = useViewerMessages().partyPicker;
    const describe = useDescription();
    const [term, setTerm] = useState('');
    const [found, setFound] = useState<Offers | null>(null);
    const look = () => {
        if (term.trim() !== '') void search(term.trim()).then(setFound);
    };
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            {chosen === null ? null : (
                <div className="flex items-center gap-2">
                    <p className="min-w-0 text-sm font-medium break-words" role="status">
                        {typeof chosen === 'string' ? chosen : describe(chosen)}
                    </p>
                    {onClear ? (
                        <Button
                            type="button"
                            variant="ghost"
                            size="icon-sm"
                            aria-label={fill(t.clear, { label })}
                            onClick={onClear}
                        >
                            <XIcon aria-hidden="true" />
                        </Button>
                    ) : null}
                </div>
            )}
            <div className="flex gap-2">
                <Input
                    id={id}
                    type="search"
                    autoComplete="off"
                    placeholder={placeholder}
                    value={term}
                    onChange={(event) => setTerm(event.target.value)}
                    onKeyDown={(event) => {
                        if (event.key === 'Enter') {
                            event.preventDefault();
                            look();
                        }
                    }}
                    aria-invalid={error ? true : undefined}
                />
                <Button type="button" variant="outline" size="icon" aria-label={placeholder} onClick={look}>
                    <SearchIcon aria-hidden="true" />
                </Button>
            </div>
            {found?.failure ? (
                <p className="text-muted-foreground text-sm" role="status">
                    {found.failure.status === null ? t.failedPlain : fill(t.failed, { status: found.failure.status })}
                </p>
            ) : found && found.parties.length === 0 ? (
                <p className="text-muted-foreground text-sm" role="status">
                    {t.noMatch}
                </p>
            ) : found ? (
                <ul className="flex flex-col gap-1" aria-label={label}>
                    {found.parties.map((party) => (
                        <li key={party.uid}>
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                className="h-auto w-full justify-start text-left whitespace-normal"
                                onClick={() => {
                                    onChoose(party);
                                    setFound(null);
                                    setTerm('');
                                }}
                            >
                                {describe(party)}
                            </Button>
                        </li>
                    ))}
                </ul>
            ) : line && chosen === null ? (
                <FieldDescription>{line}</FieldDescription>
            ) : null}
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { type FormEvent, useEffect, useState } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { findParties, partyHref, RELATIONSHIPS } from '@/lib/party';
import type { Part, PartyChoice } from '@/types/view';

/** How long the picker waits after a keystroke before it asks the CDR, in milliseconds. */
const PAUSE = 300;

/** The picker of the other party: a search, and the parties it finds as radio buttons. */
function OtherParty({
    chosen,
    onChoose,
    error,
}: Readonly<{ chosen: PartyChoice | null; onChoose: (party: PartyChoice | null) => void; error: string | undefined }>) {
    const messages = useViewerMessages();
    const t = messages.party.add;
    const [term, setTerm] = useState('');
    const [found, setFound] = useState<Part<PartyChoice[]> | null>(null);

    useEffect(() => {
        if (term.trim() === '') return;
        const asked = new AbortController();
        const timer = setTimeout(() => {
            void findParties(term, asked.signal).then((answer) => {
                if (!asked.signal.aborted) setFound(answer);
            });
        }, PAUSE);
        return () => {
            clearTimeout(timer);
            asked.abort();
        };
    }, [term]);

    const search = (value: string) => {
        setTerm(value);
        setFound(null);
        onChoose(null);
    };
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor="relationship-other">{t.other}</FieldLabel>
            <Input
                id="relationship-other"
                type="search"
                autoComplete="off"
                placeholder={t.search}
                aria-invalid={error ? true : undefined}
                value={term}
                onChange={(event) => search(event.target.value)}
            />
            <div aria-live="polite">
                {found?.state === 'failed' ? <FailureNote failure={found.failure} /> : null}
                {found?.state === 'read' && found.value.length === 0 ? (
                    <FieldDescription>{t.nothingFound}</FieldDescription>
                ) : null}
                {found?.state === 'read' && found.value.length > 0 ? (
                    <fieldset className="flex max-h-44 flex-col overflow-y-auto rounded-md border p-1">
                        <legend className="sr-only">{t.found}</legend>
                        {found.value.map((party) => (
                            <label
                                key={party.uid}
                                className="hover:bg-muted flex min-h-9 items-center gap-2 rounded-sm px-2 text-sm"
                            >
                                <input
                                    type="radio"
                                    name="relationship-party"
                                    className="accent-primary size-4"
                                    checked={chosen?.uid === party.uid}
                                    onChange={() => onChoose(party)}
                                />
                                <span>{party.name ?? messages.party.unnamed}</span>
                                <span className="text-muted-foreground">
                                    {messages.parties.kinds[party.kind] ?? party.kind}
                                </span>
                            </label>
                        ))}
                    </fieldset>
                ) : null}
            </div>
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

/** The dialog that adds a relationship between the party the page shows and another one. */
export function AddRelationship({
    uid,
    name,
    open,
    onOpenChange,
}: Readonly<{ uid: string; name: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().party.add;
    const [other, setOther] = useState<PartyChoice | null>(null);
    const form = useForm({ other: '', name: '', direction: 'outgoing', from: '', to: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const message = (key: string) => {
        const code = errors[key];
        return code ? (t.errors[code] ?? code) : undefined;
    };
    const ends = { party: name, other: other?.name ?? t.otherParty };
    const directions = [
        { value: 'outgoing', label: fill(t.outgoing, ends) },
        { value: 'incoming', label: fill(t.incoming, ends) },
    ];
    const shown = (next: boolean) => {
        if (!next) {
            form.reset();
            form.clearErrors();
            setOther(null);
        }
        onOpenChange(next);
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, other: other?.uid ?? '' }));
        form.post(`${partyHref(uid)}/relationships`, {
            preserveScroll: true,
            onSuccess: () => shown(false),
        });
    };
    const day = (id: 'from' | 'to', label: string, hint?: string) => (
        <Field data-invalid={errors[id] ? true : undefined}>
            <FieldLabel htmlFor={`relationship-${id}`}>{label}</FieldLabel>
            <Input
                id={`relationship-${id}`}
                type="date"
                aria-invalid={errors[id] ? true : undefined}
                value={form.data[id]}
                onChange={(event) => form.setData(id, event.target.value)}
            />
            {hint ? <FieldDescription>{hint}</FieldDescription> : null}
            {errors[id] ? <FieldError>{message(id)}</FieldError> : null}
        </Field>
    );
    return (
        <Dialog open={open} onOpenChange={shown}>
            <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
                <form onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>{t.title}</DialogTitle>
                        <DialogDescription>{fill(t.line, { party: name })}</DialogDescription>
                    </DialogHeader>
                    <RefusalAlert code={errors.cdr} explain={t.refusals} />
                    <FieldGroup>
                        <OtherParty chosen={other} onChoose={setOther} error={message('other')} />
                        <Field data-invalid={errors.name ? true : undefined}>
                            <FieldLabel htmlFor="relationship-name">{t.relationship}</FieldLabel>
                            <Input
                                id="relationship-name"
                                list="relationship-names"
                                autoComplete="off"
                                placeholder={t.relationshipPlaceholder}
                                aria-invalid={errors.name ? true : undefined}
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                            />
                            <datalist id="relationship-names">
                                {RELATIONSHIPS.map((relationship) => (
                                    <option key={relationship} value={relationship} />
                                ))}
                            </datalist>
                            {errors.name ? <FieldError>{message('name')}</FieldError> : null}
                        </Field>
                        <Field data-invalid={errors.direction ? true : undefined}>
                            <FieldLabel htmlFor="relationship-direction">{t.direction}</FieldLabel>
                            <Select
                                items={directions}
                                value={form.data.direction}
                                onValueChange={(value) => form.setData('direction', value ?? 'outgoing')}
                            >
                                <SelectTrigger id="relationship-direction" className="w-full">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {directions.map((direction) => (
                                        <SelectItem key={direction.value} value={direction.value}>
                                            {direction.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                            {errors.direction ? <FieldError>{message('direction')}</FieldError> : null}
                        </Field>
                        <div className="grid gap-4 sm:grid-cols-2">
                            {day('from', t.from)}
                            {day('to', t.to, t.toLine)}
                        </div>
                    </FieldGroup>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => shown(false)}>
                            {t.cancel}
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {t.confirm}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

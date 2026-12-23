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
import { type FormEvent, useState } from 'react';

import { PartyPicker } from '@/components/PartyPicker';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { offersAt } from '@/lib/parties';
import { partyHref, RELATIONSHIPS } from '@/lib/party';
import type { PartyRow } from '@/types/view';

/** The dialog that adds a relationship between the party the page shows and another one. */
export function AddRelationship({
    uid,
    name,
    open,
    onOpenChange,
}: Readonly<{ uid: string; name: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const messages = useViewerMessages();
    const t = messages.party.add;
    const [other, setOther] = useState<PartyRow | null>(null);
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
                        <PartyPicker
                            id="relationship-other"
                            label={t.other}
                            placeholder={t.search}
                            error={message('other')}
                            chosen={other}
                            search={(term) => offersAt('/parties/offers', { q: term, sought: 'party' })}
                            onChoose={setOther}
                        />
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
                            <FieldDescription>{t.relationshipLine}</FieldDescription>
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

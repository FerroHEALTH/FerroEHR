// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    ConfirmDialog,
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
    Textarea,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { useState } from 'react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { csrfToken } from '@/lib/session';
import type { Failure } from '@/types/view';

/** A party a role can go to, as the search offers it (`handlers::give::Actor`). */
type Actor = { id: string; name: string | null; kind: 'PERSON' | 'ORGANISATION' | 'GROUP' | 'AGENT' };

/** The parties whose name holds `term` or whose identifier it is; the term travels in the body. */
async function searchActors(term: string): Promise<{ actors: Actor[]; failure: Failure | null }> {
    const body = new URLSearchParams({ q: term });
    const answer = await fetch('/access-policy/actors', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { Accept: 'application/json', 'X-CSRF-TOKEN': csrfToken() },
        body,
    });
    return (await answer.json()) as { actors: Actor[]; failure: Failure | null };
}

/**
 * The dialog that gives a role of the access policy to a party: the CDR writes a new role the party
 * performs over the days chosen, with the reason in its audit.
 */
export function GiveGrant({
    roles,
    role,
    open,
    onOpenChange,
}: Readonly<{
    /** The roles to choose from, by id. */
    roles: { id: string; name: string }[];
    /** The role chosen at the start. */
    role?: string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().access;
    const kinds = useViewerMessages().parties.kinds;
    const form = useForm({ role: role ?? '', to: '', kind: '', from: '', until: '', reason: '' });
    const [term, setTerm] = useState('');
    const [found, setFound] = useState<{ actors: Actor[]; failure: Failure | null } | null>(null);
    const [chosen, setChosen] = useState<Actor | null>(null);
    const search = () => {
        if (term.trim() === '') return;
        void searchActors(term.trim()).then(setFound);
    };
    const choose = (actor: Actor) => {
        setChosen(actor);
        form.setData((data) => ({ ...data, to: actor.id, kind: actor.kind }));
    };
    const submit = () =>
        form.post('/access-policy/grants', {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                setChosen(null);
                setFound(null);
                setTerm('');
                onOpenChange(false);
            },
        });
    const label = (actor: Actor) => `${actor.name ?? actor.id} · ${kinds[actor.kind]}`;
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.giveTitle}
            description={t.giveLine}
            confirmLabel={t.giveConfirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <Field data-invalid={form.errors.to ? true : undefined}>
                    <FieldLabel htmlFor="give-to">{t.giveTo}</FieldLabel>
                    {chosen ? (
                        <div className="flex items-center justify-between gap-2">
                            <p className="text-sm">{label(chosen)}</p>
                            <Button variant="ghost" size="sm" onClick={() => setChosen(null)}>
                                {t.giveSearch}
                            </Button>
                        </div>
                    ) : (
                        <>
                            <div className="flex gap-2">
                                <Input
                                    id="give-to"
                                    type="search"
                                    placeholder={t.giveSearch}
                                    value={term}
                                    onChange={(event) => setTerm(event.target.value)}
                                    onKeyDown={(event) => {
                                        if (event.key === 'Enter') {
                                            event.preventDefault();
                                            search();
                                        }
                                    }}
                                    aria-invalid={form.errors.to ? true : undefined}
                                />
                                <Button variant="outline" onClick={search}>
                                    {t.giveSearch}
                                </Button>
                            </div>
                            {found?.failure ? (
                                <p className="text-muted-foreground text-sm" role="status">
                                    {fill(t.giveSearchFailed, { status: found.failure.status ?? '' })}
                                </p>
                            ) : found && found.actors.length === 0 ? (
                                <p className="text-muted-foreground text-sm" role="status">
                                    {t.giveNoMatch}
                                </p>
                            ) : found ? (
                                <ul className="flex flex-col gap-1" aria-label={t.giveTo}>
                                    {found.actors.map((actor) => (
                                        <li key={actor.id}>
                                            <Button
                                                variant="ghost"
                                                size="sm"
                                                className="w-full justify-start"
                                                onClick={() => choose(actor)}
                                            >
                                                {label(actor)}
                                            </Button>
                                        </li>
                                    ))}
                                </ul>
                            ) : null}
                        </>
                    )}
                    {form.errors.to || form.errors.kind ? <FieldError>{t.giveToError}</FieldError> : null}
                </Field>
                <Field data-invalid={form.errors.role ? true : undefined}>
                    <FieldLabel htmlFor="give-role">{t.giveRoleLabel}</FieldLabel>
                    <Select
                        items={roles.map((item) => ({ value: item.id, label: item.name }))}
                        value={form.data.role}
                        onValueChange={(next: string | null) => next !== null && form.setData('role', next)}
                    >
                        <SelectTrigger
                            id="give-role"
                            aria-label={t.giveRoleLabel}
                            className="w-full"
                            aria-invalid={form.errors.role ? true : undefined}
                        >
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {roles.map((item) => (
                                <SelectItem key={item.id} value={item.id}>
                                    {item.name}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    {form.errors.role ? <FieldError>{t.giveRoleError}</FieldError> : null}
                </Field>
                <div className="grid gap-4 sm:grid-cols-2">
                    <Field data-invalid={form.errors.from ? true : undefined}>
                        <FieldLabel htmlFor="give-from">{t.giveFrom}</FieldLabel>
                        <Input
                            id="give-from"
                            type="date"
                            value={form.data.from}
                            onChange={(event) => form.setData('from', event.target.value)}
                            required
                            aria-invalid={form.errors.from ? true : undefined}
                        />
                        {form.errors.from ? <FieldError>{t.giveFromError}</FieldError> : null}
                    </Field>
                    <Field data-invalid={form.errors.until ? true : undefined}>
                        <FieldLabel htmlFor="give-until">{t.giveUntil}</FieldLabel>
                        <Input
                            id="give-until"
                            type="date"
                            value={form.data.until}
                            onChange={(event) => form.setData('until', event.target.value)}
                            aria-invalid={form.errors.until ? true : undefined}
                        />
                        <FieldDescription>{t.giveUntilLine}</FieldDescription>
                        {form.errors.until ? <FieldError>{t.giveUntilError}</FieldError> : null}
                    </Field>
                </div>
                <Field data-invalid={form.errors.reason ? true : undefined}>
                    <FieldLabel htmlFor="give-reason">{t.giveReason}</FieldLabel>
                    <Textarea
                        id="give-reason"
                        value={form.data.reason}
                        onChange={(event) => form.setData('reason', event.target.value)}
                        maxLength={500}
                        required
                        aria-invalid={form.errors.reason ? true : undefined}
                    />
                    {form.errors.reason ? <FieldError>{t.giveReasonError}</FieldError> : null}
                </Field>
            </FieldGroup>
        </ConfirmDialog>
    );
}

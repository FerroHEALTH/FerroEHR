// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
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
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    Textarea,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { type FormEvent, useState } from 'react';

import { PartyPicker } from '@/components/PartyPicker';
import { useViewerMessages } from '@/lang';
import { offersAt } from '@/lib/parties';
import type { PartyRow } from '@/types/view';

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
    const t = useViewerMessages().grants;
    const form = useForm({ role: role ?? '', to: '', kind: '', from: '', until: '', reason: '' });
    const [chosen, setChosen] = useState<PartyRow | null>(null);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/access-policy/grants', {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                setChosen(null);
                onOpenChange(false);
            },
        });
    };
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent size="md">
                <form onSubmit={submit} noValidate className="flex h-full flex-col">
                    <SheetHeader>
                        <SheetTitle>{t.giveTitle}</SheetTitle>
                        <SheetDescription>{t.giveLine}</SheetDescription>
                    </SheetHeader>
                    <FieldGroup className="flex-1 overflow-y-auto px-4">
                        <PartyPicker
                            id="give-to"
                            label={t.giveTo}
                            placeholder={t.giveSearch}
                            error={form.errors.to || form.errors.kind ? t.giveToError : undefined}
                            chosen={chosen}
                            search={(term) => offersAt('/parties/offers', { q: term, sought: 'actor' })}
                            onChoose={(party) => {
                                setChosen(party);
                                form.setData((data) => ({ ...data, to: party.uid, kind: party.kind ?? '' }));
                            }}
                        />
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
                    <SheetFooter className="flex-row">
                        <Button type="submit" disabled={form.processing}>
                            {t.giveConfirm}
                        </Button>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.giveCancel}
                        </Button>
                    </SheetFooter>
                </form>
            </SheetContent>
        </Sheet>
    );
}

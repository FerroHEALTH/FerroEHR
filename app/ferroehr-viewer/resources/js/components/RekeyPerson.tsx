// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { ConfirmDialog, Field, FieldDescription, FieldError, FieldGroup, FieldLabel, Input } from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { partyHref } from '@/lib/party';

/** "Change binding key…": gives the person `uid` another id at an issuer, by which a login is taken for them. */
export function RekeyPerson({
    uid,
    open,
    onOpenChange,
}: Readonly<{ uid: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().party;
    const form = useForm({ issuer: '', key: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = () =>
        form.post(partyHref(uid, 'binding-key'), {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onOpenChange(false);
            },
        });
    const field = (name: 'issuer' | 'key', label: string, line: string, error: string) => (
        <Field data-invalid={errors[name] ? true : undefined}>
            <FieldLabel htmlFor={`rekey-${name}`}>{label}</FieldLabel>
            <Input
                id={`rekey-${name}`}
                value={form.data[name]}
                onChange={(event) => form.setData(name, event.target.value)}
                className="font-mono"
                autoComplete="off"
                spellCheck={false}
                required
                aria-invalid={errors[name] ? true : undefined}
            />
            <FieldDescription>{line}</FieldDescription>
            {errors[name] ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.rekeyTitle}
            description={t.rekeyLine}
            confirmLabel={t.rekeyConfirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <RefusalAlert code={errors.cdr} explain={t.rekeyRefusals} />
                {field('issuer', t.rekeyIssuer, t.rekeyIssuerLine, t.rekeyIssuerError)}
                {field('key', t.rekeyKey, t.rekeyKeyLine, t.rekeyKeyError)}
                <p className="text-muted-foreground text-sm">{t.adminRole}</p>
            </FieldGroup>
        </ConfirmDialog>
    );
}

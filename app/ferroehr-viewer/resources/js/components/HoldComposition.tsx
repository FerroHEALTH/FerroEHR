// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    ConfirmDialog,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Textarea,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';

import { useViewerMessages } from '@/lang';
import { compositionHref } from '@/lib/ehr';

/**
 * The dialog that holds a composition from the person's own access, EHDS Art. 3(3): the basis the
 * register shows and the last day of the hold, posted once the professional confirms.
 */
export function HoldComposition({
    ehrId,
    uid,
    name,
    open,
    onOpenChange,
}: Readonly<{ ehrId: string; uid: string; name: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().hold;
    const form = useForm({ basis: '', until: '' });
    const submit = () =>
        form.post(`${compositionHref(ehrId, uid)}/hold`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onOpenChange(false);
            },
        });
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={onOpenChange}
            title={t.title}
            description={t.line}
            confirmLabel={t.confirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <Field>
                    <FieldLabel>{t.composition}</FieldLabel>
                    <p className="text-sm">{name}</p>
                </Field>
                <Field data-invalid={form.errors.basis ? true : undefined}>
                    <FieldLabel htmlFor="hold-basis">{t.basis}</FieldLabel>
                    <Textarea
                        id="hold-basis"
                        value={form.data.basis}
                        onChange={(event) => form.setData('basis', event.target.value)}
                        maxLength={500}
                        required
                        aria-invalid={form.errors.basis ? true : undefined}
                    />
                    {form.errors.basis ? <FieldError>{t.basisError}</FieldError> : null}
                </Field>
                <Field data-invalid={form.errors.until ? true : undefined}>
                    <FieldLabel htmlFor="hold-until">{t.until}</FieldLabel>
                    <Input
                        id="hold-until"
                        type="date"
                        value={form.data.until}
                        onChange={(event) => form.setData('until', event.target.value)}
                        aria-invalid={form.errors.until ? true : undefined}
                    />
                    <FieldDescription>{t.untilLine}</FieldDescription>
                    {form.errors.until ? <FieldError>{t.untilError}</FieldError> : null}
                </Field>
            </FieldGroup>
        </ConfirmDialog>
    );
}

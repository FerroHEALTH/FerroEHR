// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    ConfirmDialog,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Textarea,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { useId } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';

/**
 * The confirmation before something the CDR versions is deleted: `title` names it, `description`
 * says what stays readable, and the reason goes into the deleted version's audit details. A refusal
 * is drawn in the dialog beside the kept reason.
 */
export function DeleteWithReason({
    href,
    title,
    description,
    confirmLabel,
    open,
    onOpenChange,
}: Readonly<{
    /** Where the `DELETE` goes. */
    href: string;
    title: string;
    description: string;
    confirmLabel: string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().deletion;
    const id = useId();
    const form = useForm({ reason: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    return (
        <ConfirmDialog
            open={open}
            onOpenChange={(next) => {
                if (!next) form.clearErrors();
                onOpenChange(next);
            }}
            title={title}
            description={description}
            confirmLabel={confirmLabel}
            onConfirm={() => form.delete(href, { onSuccess: () => onOpenChange(false) })}
            destructive
            processing={form.processing}
        >
            <Field data-invalid={errors.reason ? true : undefined}>
                <FieldLabel htmlFor={id}>{t.reason}</FieldLabel>
                <Textarea
                    id={id}
                    rows={2}
                    maxLength={500}
                    aria-invalid={errors.reason ? true : undefined}
                    value={form.data.reason}
                    onChange={(event) => form.setData('reason', event.target.value)}
                />
                <FieldDescription>{t.reasonLine}</FieldDescription>
                {errors.reason ? <FieldError>{t.errors[errors.reason] ?? errors.reason}</FieldError> : null}
            </Field>
            {errors.version ? (
                <Alert variant="destructive">
                    <AlertDescription>{t.stale}</AlertDescription>
                </Alert>
            ) : null}
            <RefusalAlert code={errors.cdr} />
        </ConfirmDialog>
    );
}

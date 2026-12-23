// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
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

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';

/**
 * The dialog that holds the whole record from disposal: the ground, and the jurisdiction for a
 * record that has none recorded, posted once the user confirms.
 */
export function HoldDisposal({
    ehrId,
    jurisdiction,
    territory,
    open,
    onOpenChange,
}: Readonly<{
    ehrId: string;
    /** The jurisdiction the CDR holds for the record, which a hold keeps. */
    jurisdiction: string | null;
    /** The site's country, offered when the record has no jurisdiction. */
    territory: string | null;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().legalMarks;
    const form = useForm({ ground: '', jurisdiction: territory ?? '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = () =>
        form.post(`${recordHref(ehrId, 'legal-marks')}/disposal-hold`, {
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
            title={t.disposalTitle}
            description={t.disposalLine}
            confirmLabel={t.disposalConfirm}
            onConfirm={submit}
            processing={form.processing}
        >
            <FieldGroup>
                <RefusalAlert code={errors.cdr} />
                {errors.held ? (
                    <Alert variant="destructive">
                        <AlertDescription>{t.disposalHeldAlready}</AlertDescription>
                    </Alert>
                ) : null}
                <Field data-invalid={errors.ground ? true : undefined}>
                    <FieldLabel htmlFor="disposal-ground">{t.ground}</FieldLabel>
                    <Textarea
                        id="disposal-ground"
                        value={form.data.ground}
                        onChange={(event) => form.setData('ground', event.target.value)}
                        maxLength={500}
                        required
                        aria-invalid={errors.ground ? true : undefined}
                    />
                    <FieldDescription>{t.disposalGroundLine}</FieldDescription>
                    {errors.ground ? <FieldError>{t.disposalGroundError}</FieldError> : null}
                </Field>
                {jurisdiction === null ? (
                    <Field data-invalid={errors.jurisdiction ? true : undefined}>
                        <FieldLabel htmlFor="disposal-jurisdiction">{t.jurisdiction}</FieldLabel>
                        <Input
                            id="disposal-jurisdiction"
                            value={form.data.jurisdiction}
                            onChange={(event) => form.setData('jurisdiction', event.target.value)}
                            maxLength={500}
                            required
                            aria-invalid={errors.jurisdiction ? true : undefined}
                        />
                        <FieldDescription>{t.jurisdictionLine}</FieldDescription>
                        {errors.jurisdiction ? <FieldError>{t.jurisdictionError}</FieldError> : null}
                    </Field>
                ) : null}
            </FieldGroup>
        </ConfirmDialog>
    );
}

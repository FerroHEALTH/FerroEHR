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
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Textarea,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import type { MarkChoice } from '@/types/view';

/**
 * The dialog that holds a composition of the record from the person's own access, EHDS Art. 3(3):
 * the composition, the basis the register shows and the last day of the hold, posted once the
 * professional confirms.
 */
export function HoldComposition({
    ehrId,
    compositions,
    label,
    open,
    onOpenChange,
}: Readonly<{
    ehrId: string;
    compositions: MarkChoice[];
    label: (choice: MarkChoice) => string;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().hold;
    const form = useForm({ composition: '', basis: '', until: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = () =>
        form.post(`${recordHref(ehrId, 'legal-marks')}/hold`, {
            preserveScroll: true,
            onSuccess: () => {
                form.reset();
                onOpenChange(false);
            },
        });
    const items = compositions.map((choice) => ({ value: choice.voId, label: label(choice) }));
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
            <FieldGroup className="text-foreground">
                <RefusalAlert code={errors.cdr} />
                <Field data-invalid={errors.composition ? true : undefined}>
                    <FieldLabel htmlFor="hold-composition">{t.composition}</FieldLabel>
                    <Select
                        items={items}
                        value={form.data.composition}
                        onValueChange={(value) => form.setData('composition', String(value ?? ''))}
                    >
                        <SelectTrigger
                            id="hold-composition"
                            className="w-full"
                            aria-invalid={errors.composition ? true : undefined}
                        >
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {items.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    {errors.composition ? <FieldError>{t.compositionError}</FieldError> : null}
                </Field>
                <Field data-invalid={errors.basis ? true : undefined}>
                    <FieldLabel htmlFor="hold-basis">{t.basis}</FieldLabel>
                    <Textarea
                        id="hold-basis"
                        value={form.data.basis}
                        onChange={(event) => form.setData('basis', event.target.value)}
                        maxLength={500}
                        required
                        aria-invalid={errors.basis ? true : undefined}
                    />
                    {errors.basis ? <FieldError>{t.basisError}</FieldError> : null}
                </Field>
                <Field data-invalid={errors.until ? true : undefined}>
                    <FieldLabel htmlFor="hold-until">{t.until}</FieldLabel>
                    <Input
                        id="hold-until"
                        type="date"
                        value={form.data.until}
                        onChange={(event) => form.setData('until', event.target.value)}
                        aria-invalid={errors.until ? true : undefined}
                    />
                    <FieldDescription>{t.untilLine}</FieldDescription>
                    {errors.until ? <FieldError>{t.untilError}</FieldError> : null}
                </Field>
            </FieldGroup>
        </ConfirmDialog>
    );
}

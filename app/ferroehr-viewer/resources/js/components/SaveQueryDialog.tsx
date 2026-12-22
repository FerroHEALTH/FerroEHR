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
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';

/** The dialog that saves the AQL as a new stored query version on the CDR. */
export function SaveQueryDialog({
    aql,
    open,
    onOpenChange,
}: Readonly<{ aql: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().query;
    const form = useForm({ namespace: '', name: '', version: '1.0.0', aql });
    const errors: Partial<Record<string, string>> = form.errors;
    const qualified = form.data.namespace.trim()
        ? `${form.data.namespace.trim()}::${form.data.name.trim()}`
        : form.data.name.trim();
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, aql }));
        form.put('/queries/stored', { preserveScroll: true });
    };
    const message = (key: string) => {
        const code = errors[key];
        return code ? (t.errors[code] ?? code) : undefined;
    };
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <form onSubmit={submit} className="flex flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>{t.saveTitle}</DialogTitle>
                        <DialogDescription>{t.saveLine}</DialogDescription>
                    </DialogHeader>
                    <FieldGroup>
                        <Field data-invalid={errors.name ? true : undefined}>
                            <FieldLabel htmlFor="save-namespace">{t.namespace}</FieldLabel>
                            <Input
                                id="save-namespace"
                                placeholder="org.example"
                                value={form.data.namespace}
                                onChange={(event) => form.setData('namespace', event.target.value)}
                            />
                        </Field>
                        <Field data-invalid={errors.name ? true : undefined}>
                            <FieldLabel htmlFor="save-name">{t.name}</FieldLabel>
                            <Input
                                id="save-name"
                                required
                                aria-invalid={errors.name ? true : undefined}
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                            />
                            <FieldError>{message('name')}</FieldError>
                        </Field>
                        <Field data-invalid={errors.version ? true : undefined}>
                            <FieldLabel htmlFor="save-version">{t.version}</FieldLabel>
                            <Input
                                id="save-version"
                                required
                                className="font-mono"
                                aria-invalid={errors.version ? true : undefined}
                                value={form.data.version}
                                onChange={(event) => form.setData('version', event.target.value)}
                            />
                            <FieldError>{message('version')}</FieldError>
                        </Field>
                    </FieldGroup>
                    {qualified ? (
                        <p className="text-muted-foreground text-sm">
                            {fill(t.savesAs, { qualified, version: form.data.version.trim() })}
                        </p>
                    ) : null}
                    <FieldError>{message('aql') ?? message('cdr')}</FieldError>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {t.saveConfirm}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

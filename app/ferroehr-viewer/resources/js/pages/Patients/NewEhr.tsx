// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    Checkbox,
    Field,
    FieldContent,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    FieldLegend,
    FieldSet,
    Input,
    PageHeader,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';

/** A new EHR: its subject, an optional EHR id and its status, posted to the CDR as an `EHR_STATUS`. */
export default function NewEhr() {
    const t = useViewerMessages().newEhr;
    const form = useForm({ namespace: '', subject: '', ehrId: '', queryable: true, modifiable: true });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/patients/new');
    };
    const subjectError = errors.subject ? t.subjectErrors[errors.subject] : undefined;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <Card className="max-w-2xl">
                    <CardContent>
                        <form onSubmit={submit} noValidate>
                            <FieldGroup>
                                <RefusalAlert code={errors.cdr} />
                                <Field>
                                    <FieldLabel htmlFor="namespace">{t.namespace}</FieldLabel>
                                    <Input
                                        id="namespace"
                                        className="font-mono"
                                        autoComplete="off"
                                        value={form.data.namespace}
                                        onChange={(event) => form.setData('namespace', event.target.value)}
                                    />
                                    <FieldDescription>{t.namespaceLine}</FieldDescription>
                                </Field>
                                <Field data-invalid={subjectError ? true : undefined}>
                                    <FieldLabel htmlFor="subject">{t.subject}</FieldLabel>
                                    <Input
                                        id="subject"
                                        className="font-mono"
                                        autoComplete="off"
                                        placeholder={t.subjectPlaceholder}
                                        aria-invalid={subjectError ? true : undefined}
                                        value={form.data.subject}
                                        onChange={(event) => form.setData('subject', event.target.value)}
                                    />
                                    <FieldDescription>{t.subjectLine}</FieldDescription>
                                    {subjectError ? <FieldError>{subjectError}</FieldError> : null}
                                </Field>
                                <Field data-invalid={errors.ehrId ? true : undefined}>
                                    <FieldLabel htmlFor="ehr-id">{t.ehrId}</FieldLabel>
                                    <Input
                                        id="ehr-id"
                                        className="font-mono"
                                        autoComplete="off"
                                        placeholder={t.ehrIdPlaceholder}
                                        aria-invalid={errors.ehrId ? true : undefined}
                                        value={form.data.ehrId}
                                        onChange={(event) => form.setData('ehrId', event.target.value)}
                                    />
                                    {errors.ehrId ? <FieldError>{t.ehrIdError}</FieldError> : null}
                                </Field>
                                <FieldSet>
                                    <FieldLegend variant="label">{t.status}</FieldLegend>
                                    <FieldGroup className="gap-3">
                                        <Field orientation="horizontal">
                                            <Checkbox
                                                id="queryable"
                                                checked={form.data.queryable}
                                                onCheckedChange={(checked) => form.setData('queryable', checked)}
                                            />
                                            <FieldContent>
                                                <FieldLabel htmlFor="queryable">{t.queryable}</FieldLabel>
                                                <FieldDescription>{t.queryableLine}</FieldDescription>
                                            </FieldContent>
                                        </Field>
                                        <Field orientation="horizontal">
                                            <Checkbox
                                                id="modifiable"
                                                checked={form.data.modifiable}
                                                onCheckedChange={(checked) => form.setData('modifiable', checked)}
                                            />
                                            <FieldContent>
                                                <FieldLabel htmlFor="modifiable">{t.modifiable}</FieldLabel>
                                                <FieldDescription>{t.modifiableLine}</FieldDescription>
                                            </FieldContent>
                                        </Field>
                                    </FieldGroup>
                                </FieldSet>
                                <Field orientation="horizontal">
                                    <Button type="submit" disabled={form.processing}>
                                        {t.create}
                                    </Button>
                                    <Link href="/patients" className={buttonVariants({ variant: 'outline' })}>
                                        {t.cancel}
                                    </Link>
                                </Field>
                            </FieldGroup>
                        </form>
                    </CardContent>
                </Card>
            </div>
        </>
    );
}

NewEhr.layout = (): FrameProps => ({ crumbs: [{ nav: 'patients', href: '/patients' }, { nav: 'newEhr' }] });

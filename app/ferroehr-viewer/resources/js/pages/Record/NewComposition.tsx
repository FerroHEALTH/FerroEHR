// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    DefinitionList,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router, useForm, usePage } from '@inertiajs/react';
import type { FormEvent, ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { TemplateFields } from '@/components/TemplateFields';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { postedValues, startingValues, type Values } from '@/lib/form';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow, TemplateForm } from '@/types/view';

/** The page's props (`handlers::compose::new`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    templates: Part<string[]>;
    template: string | null;
    form: Part<TemplateForm> | null;
    settings: { chosen: string; codes: string[] };
    now: string;
};

/** The instant `iso` as a `datetime-local` value in this browser's time zone, to the minute. */
function localMinute(iso: string): string {
    const at = new Date(iso);
    const pad = (value: number) => String(value).padStart(2, '0');
    return `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}T${pad(at.getHours())}:${pad(at.getMinutes())}`;
}

/** The `datetime-local` value `local` as an RFC 3339 instant, or empty when it names none. */
function instant(local: string): string {
    const at = new Date(local);
    return local === '' || Number.isNaN(at.getTime()) ? '' : at.toISOString();
}

/** The template picker: a pick reloads the page with the form of the template picked. */
function TemplatePicker({
    ehrId,
    templates,
    template,
}: Readonly<{ ehrId: string; templates: string[]; template: string | null }>) {
    const t = useViewerMessages().newComposition;
    const items = templates.map((id) => ({ value: id, label: id }));
    return (
        <Field>
            <FieldLabel htmlFor="template">{t.template}</FieldLabel>
            <Select
                items={items}
                value={template}
                onValueChange={(next: string | null) =>
                    next !== null && router.get(recordHref(ehrId, 'compositions/new'), { template: next })
                }
            >
                <SelectTrigger id="template" className="w-full font-mono text-[13px]">
                    <SelectValue placeholder={t.pickTemplate} />
                </SelectTrigger>
                <SelectContent>
                    {items.map((item) => (
                        <SelectItem key={item.value} value={item.value} className="font-mono text-[13px]">
                            {item.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            <FieldDescription>{t.templateLine}</FieldDescription>
        </Field>
    );
}

/** The form of the template picked: the event's start and setting, the template's fields, and the context block. */
function Compose({
    ehrId,
    form: templateForm,
    settings,
    now,
    picker,
}: Readonly<{
    ehrId: string;
    form: TemplateForm;
    settings: Props['settings'];
    now: string;
    picker: ReactNode;
}>) {
    const t = useViewerMessages().newComposition;
    const locale = useLocale();
    const { user, site } = usePage().props;
    const form = useForm({
        template: templateForm.template,
        start: localMinute(now),
        setting: settings.chosen,
        values: startingValues(templateForm),
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({
            ...data,
            start: instant(data.start),
            values: postedValues(templateForm, data.values),
        }));
        form.post(recordHref(ehrId, 'compositions/new'));
    };
    const setValue = (key: string, value: string) =>
        form.setData('values', { ...form.data.values, [key]: value } as Values);
    const settingItems = settings.codes.map((code) => ({ value: code, label: t.settings[code] ?? code }));
    const language = new Intl.DisplayNames([locale], { type: 'language' }).of(templateForm.language);
    const contextError = ['territory', 'composer', 'values', 'template']
        .map((key) => (errors[key] ? (t.errors[key === 'values' ? errors[key] : key] ?? errors[key]) : undefined))
        .find((message) => message !== undefined);
    return (
        <form onSubmit={submit} noValidate className="flex flex-wrap items-start gap-6">
            <div className="flex min-w-0 flex-[3_1_35rem] flex-col gap-4">
                <h2 className="text-xl font-semibold">{t.title}</h2>
                <Card>
                    <CardContent className="grid grid-cols-[repeat(auto-fit,minmax(13.75rem,1fr))] gap-4">
                        {picker}
                        <Field data-invalid={errors.start ? true : undefined}>
                            <FieldLabel htmlFor="start">{t.start}</FieldLabel>
                            <Input
                                id="start"
                                type="datetime-local"
                                aria-invalid={errors.start ? true : undefined}
                                value={form.data.start}
                                onChange={(event) => form.setData('start', event.target.value)}
                            />
                            {errors.start ? <FieldError>{t.errors.start}</FieldError> : null}
                        </Field>
                        <Field data-invalid={errors.setting ? true : undefined}>
                            <FieldLabel htmlFor="setting">{t.setting}</FieldLabel>
                            <Select
                                items={settingItems}
                                value={form.data.setting}
                                onValueChange={(next: string | null) => next !== null && form.setData('setting', next)}
                            >
                                <SelectTrigger id="setting" className="w-full">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {settingItems.map((item) => (
                                        <SelectItem key={item.value} value={item.value}>
                                            {item.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                            {errors.setting ? <FieldError>{t.errors.setting}</FieldError> : null}
                        </Field>
                    </CardContent>
                </Card>
                <TemplateFields form={templateForm} values={form.data.values} errors={errors} onChange={setValue} />
            </div>
            <Card className="min-w-0 flex-[1_1_17.5rem] lg:sticky lg:top-4">
                <CardContent className="flex flex-col gap-4">
                    <DefinitionList
                        items={[
                            { id: 'composer', label: t.composer, value: user?.name ?? t.unknown },
                            { id: 'facility', label: t.facility, value: site.organisation || t.unknown },
                            { id: 'language', label: t.language, value: language ?? templateForm.language },
                        ]}
                    />
                    <RefusalAlert code={errors.cdr} explain={t.refusals} />
                    {contextError ? <FieldError>{contextError}</FieldError> : null}
                    <p className="text-muted-foreground text-sm">{t.note}</p>
                    <div className="flex flex-wrap gap-2">
                        <Button type="submit" disabled={form.processing}>
                            {t.commit}
                        </Button>
                        <Link
                            href={recordHref(ehrId, 'compositions')}
                            className={buttonVariants({ variant: 'outline' })}
                        >
                            {t.cancel}
                        </Link>
                    </div>
                </CardContent>
            </Card>
        </form>
    );
}

/**
 * A new composition of a record: a template is picked, the form it builds is filled, and the commit
 * posts it to the CDR as a FLAT document of that template. A refusal is drawn beside the kept input.
 */
export default function NewComposition({ ehrId, record, templates, template, form, settings, now }: Readonly<Props>) {
    const t = useViewerMessages().newComposition;
    const picker =
        templates.state === 'read' ? (
            <TemplatePicker ehrId={ehrId} templates={templates.value} template={template} />
        ) : (
            <FailureNote failure={templates.failure} />
        );
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="compositions" now={now} />
                <Link
                    href={recordHref(ehrId, 'compositions')}
                    className="text-muted-foreground text-sm hover:underline"
                >
                    ‹ {t.back}
                </Link>
                {form?.state === 'read' ? (
                    <Compose
                        key={form.value.template}
                        ehrId={ehrId}
                        form={form.value}
                        settings={settings}
                        now={now}
                        picker={picker}
                    />
                ) : (
                    <div className="flex max-w-3xl flex-col gap-4">
                        <h2 className="text-xl font-semibold">{t.title}</h2>
                        <Card>
                            <CardContent className="flex flex-col gap-4">
                                {picker}
                                {form?.state === 'failed' ? (
                                    <FailureNote failure={form.failure} />
                                ) : (
                                    <p className="text-muted-foreground text-sm">{t.noTemplate}</p>
                                )}
                            </CardContent>
                        </Card>
                    </div>
                )}
            </div>
        </>
    );
}

NewComposition.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'newComposition' },
    ],
});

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
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router, useForm, usePage } from '@inertiajs/react';
import type { FormEvent, ReactNode } from 'react';

import { EventFields } from '@/components/EventFields';
import { BarredTemplates } from '@/components/BarredTemplates';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { TemplateFields } from '@/components/TemplateFields';
import { useViewerMessages } from '@/lang';
import { useReach } from '@/lib/reach';
import { recordHref } from '@/lib/ehr';
import { instant, localMinute } from '@/lib/minute';
import { postedValues, startingSetting, startingValues, type Values } from '@/lib/form';
import type { FrameProps } from '@/types/global';
import type { Part, PatientRow, TemplateForm } from '@/types/view';

/** The page's props (`handlers::compose::new`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    templates: Part<string[]>;
    template: string | null;
    /** The name of the person the CDR records as the composer, `null` when it is not known. */
    composer: Part<string | null>;
    form: Part<TemplateForm> | null;
    now: string;
};

/** The template picker: a pick reloads the page with the form of the template picked. */
function TemplatePicker({
    ehrId,
    templates,
    template,
}: Readonly<{ ehrId: string; templates: string[]; template: string | null }>) {
    const t = useViewerMessages().newComposition;
    const { barredTemplates } = useReach();
    const items = templates.filter((id) => !barredTemplates.includes(id)).map((id) => ({ value: id, label: id }));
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
            <BarredTemplates of={templates} />
        </Field>
    );
}

/** The form of the template picked: the event's start and setting, the template's fields, and the context block. */
function Compose({
    ehrId,
    form: templateForm,
    composer,
    now,
    picker,
}: Readonly<{
    ehrId: string;
    form: TemplateForm;
    composer: Props['composer'];
    now: string;
    picker: ReactNode;
}>) {
    const t = useViewerMessages().newComposition;
    const locale = useLocale();
    const { site } = usePage().props;
    const form = useForm({
        template: templateForm.template,
        start: localMinute(now),
        setting: startingSetting(templateForm),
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
                        <EventFields
                            event={form.data}
                            settings={templateForm.settings}
                            errors={errors}
                            onChange={(change) => form.setData((data) => ({ ...data, ...change }))}
                        />
                    </CardContent>
                </Card>
                <TemplateFields form={templateForm} values={form.data.values} errors={errors} onChange={setValue} />
            </div>
            <Card className="min-w-0 flex-[1_1_17.5rem] lg:sticky lg:top-4">
                <CardContent className="flex flex-col gap-4">
                    <DefinitionList
                        items={[
                            {
                                id: 'composer',
                                label: t.composer,
                                value:
                                    composer.state === 'read' ? (
                                        (composer.value ?? t.unknown)
                                    ) : (
                                        <FailureNote failure={composer.failure} />
                                    ),
                            },
                            { id: 'facility', label: t.facility, value: site.organisation || t.unknown },
                            { id: 'language', label: t.language, value: language ?? templateForm.language },
                        ]}
                    />
                    <RefusalAlert code={errors.cdr} explain={t.refusals} where={errors.refused} />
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
export default function NewComposition({ ehrId, record, templates, template, composer, form, now }: Readonly<Props>) {
    const t = useViewerMessages().newComposition;
    const { barredTemplates } = useReach();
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
                {form?.state === 'read' && !barredTemplates.includes(form.value.template) ? (
                    <Compose
                        key={form.value.template}
                        ehrId={ehrId}
                        form={form.value}
                        composer={composer}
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

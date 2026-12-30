// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Button,
    buttonVariants,
    Card,
    CardContent,
    DefinitionList,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Textarea,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { Fragment, type FormEvent } from 'react';

import { CodeSelect } from '@/components/CodeSelect';
import { FailureNote } from '@/components/FailureNote';
import { LifecycleSelect } from '@/components/LifecycleSelect';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { TemplateFields } from '@/components/TemplateFields';
import { useViewerMessages } from '@/lang';
import { compositionHref, recordHref } from '@/lib/ehr';
import { postedValues, startingValues, type Values } from '@/lib/form';
import { fill } from '@/lib/format';
import { INCOMPLETE, keptState } from '@/lib/lifecycle';
import type { FrameProps } from '@/types/global';
import type { EditedVersion, OpenedForm, Part, PatientRow, TemplateForm } from '@/types/view';

/** The page's props (`handlers::compose::edit`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    version: Part<EditedVersion>;
    /** `null` for a version of no template, its value `null` for one the form does not open. */
    form: Part<OpenedForm | null> | null;
    changeTypes: string[];
    now: string;
};

/** A version id as the canvas abbreviates it, on one line where it fits and broken before a `::` where it does not. */
function VersionId({ uid }: Readonly<{ uid: string }>) {
    const [object = '', ...rest] = uid.split('::');
    return (
        <span className="font-mono text-xs wrap-anywhere" title={uid}>
            {rest.length > 0 ? `${object.slice(0, 8)}…` : object}
            {rest.map((part, index) => (
                <Fragment key={index}>
                    <wbr />
                    ::{part}
                </Fragment>
            ))}
        </span>
    );
}

/** The filled form of the version: the template's fields, then the change type, the reason and the save. */
function Amend({
    ehrId,
    version,
    form: templateForm,
    filled,
    changeTypes,
}: Readonly<{
    ehrId: string;
    version: EditedVersion;
    form: TemplateForm;
    filled: Record<string, string>;
    changeTypes: string[];
}>) {
    const t = useViewerMessages().compositionEdit;
    const name = version.name ?? templateForm.template;
    const next = version.number === null ? null : version.number + 1;
    const form = useForm({
        changeType: changeTypes[0] ?? '',
        lifecycle: keptState(version),
        reason: '',
        values: startingValues(templateForm, filled),
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, values: postedValues(templateForm, data.values) }));
        form.put(compositionHref(ehrId, version.uid));
    };
    const setValue = (key: string, value: string) =>
        form.setData('values', { ...form.data.values, [key]: value } as Values);
    const formError = ['template', 'values']
        .map((key) => (errors[key] ? (t.errors[key === 'values' ? errors[key] : key] ?? errors[key]) : undefined))
        .find((message) => message !== undefined);
    return (
        <form onSubmit={submit} noValidate className="flex flex-wrap items-start gap-6">
            <div className="flex min-w-0 flex-[3_1_35rem] flex-col gap-4">
                <h2 className="text-xl font-semibold">{fill(t.title, { name })}</h2>
                <TemplateFields
                    form={templateForm}
                    values={form.data.values}
                    errors={errors}
                    draft={form.data.lifecycle === INCOMPLETE}
                    onChange={setValue}
                />
            </div>
            <Card className="min-w-0 flex-[1_1_17.5rem] lg:sticky lg:top-4">
                <CardContent className="flex flex-col gap-4">
                    <DefinitionList
                        items={[
                            {
                                id: 'template',
                                label: t.template,
                                value: <span className="font-mono text-[13px]">{templateForm.template}</span>,
                            },
                            ...(next === null
                                ? []
                                : [{ id: 'saves', label: t.savesAs, value: fill(t.version, { next }) }]),
                            {
                                id: 'replaces',
                                label: t.replaces,
                                value: <VersionId uid={version.uid} />,
                            },
                        ]}
                    />
                    <CodeSelect
                        id="change-type"
                        label={t.changeType}
                        description={t.changeTypeLine}
                        codes={changeTypes}
                        words={t.changeTypes}
                        value={form.data.changeType}
                        error={errors.changeType ? t.errors.changeType : undefined}
                        onChange={(code) => form.setData('changeType', code)}
                    />
                    <LifecycleSelect
                        version={version}
                        value={form.data.lifecycle}
                        error={errors.lifecycle}
                        onChange={(code) => form.setData('lifecycle', code)}
                    />
                    <Field data-invalid={errors.reason ? true : undefined}>
                        <FieldLabel htmlFor="reason">{t.reason}</FieldLabel>
                        <Textarea
                            id="reason"
                            rows={3}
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
                    <RefusalAlert code={errors.cdr} explain={t.refusals} where={errors.refused} />
                    {formError ? <FieldError>{formError}</FieldError> : null}
                    <p className="text-muted-foreground text-sm">{t.note}</p>
                    <div className="flex flex-wrap gap-2">
                        <Button type="submit" disabled={form.processing}>
                            {next === null ? t.saveNew : fill(t.save, { next })}
                        </Button>
                        <Link
                            href={compositionHref(ehrId, version.uid)}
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
 * A composition edited as a new version: the form of its template, filled from the version, saved
 * with `If-Match`, the change type and the reason. A refusal, a newer version among them, is drawn
 * beside the kept input.
 */
export default function CompositionEdit({ ehrId, record, version, form, changeTypes, now }: Readonly<Props>) {
    const t = useViewerMessages().compositionEdit;
    const edited = version.state === 'read' ? version.value : null;
    const name = edited?.name ?? edited?.template ?? '';
    const failure = version.state === 'failed' ? version.failure : form?.state === 'failed' ? form.failure : null;
    const opened = form?.state === 'read' ? form.value : null;
    return (
        <>
            <Head title={fill(t.title, { name })} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="compositions" now={now} />
                {edited ? (
                    <Link
                        href={compositionHref(ehrId, edited.uid)}
                        className="text-muted-foreground text-sm hover:underline"
                    >
                        ‹ {fill(t.back, { name })}
                    </Link>
                ) : null}
                {edited && opened ? (
                    <Amend
                        ehrId={ehrId}
                        version={edited}
                        form={opened.form}
                        filled={opened.filled}
                        changeTypes={changeTypes}
                    />
                ) : (
                    <Card className="max-w-3xl">
                        <CardContent>
                            {failure ? (
                                <FailureNote failure={failure} />
                            ) : (
                                <p className="text-muted-foreground text-sm">{form ? t.notOpened : t.noTemplate}</p>
                            )}
                        </CardContent>
                    </Card>
                )}
            </div>
        </>
    );
}

CompositionEdit.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'compositions', href: recordHref(props.ehrId, 'compositions') },
        { nav: 'editComposition' },
    ],
});

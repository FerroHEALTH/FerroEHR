// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    FileDropzone,
    PageHeader,
    SegmentedChoice,
    StatusBadge,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { useEffect, useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { previewTemplate, sameArchetype, type TemplatePreview } from '@/lib/template';
import type { FrameProps } from '@/types/global';
import type { Adl, Part } from '@/types/view';

/** The file types each release takes. */
const ACCEPT: Record<Adl, string> = { '1.4': '.opt,.xml,application/xml', '2': '.adlt,.adl,text/plain' };

/** The release a file's name says, or `kept` when it says none. */
function releaseOf(file: File | null, kept: Adl): Adl {
    if (file === null) return kept;
    if (/\.(adlt|adl)$/i.test(file.name)) return '2';
    if (/\.(opt|xml)$/i.test(file.name)) return '1.4';
    return kept;
}

/**
 * The template upload: one operational template of the chosen release, previewed in the browser
 * with the archetypes it names, then uploaded to the CDR, which validates it.
 */
export default function TemplateUpload({ held }: Readonly<{ held: Part<string[]> }>) {
    const t = useViewerMessages().templateUpload;
    const form = useForm<{ adl: Adl; template: File | null }>({ adl: '1.4', template: null });
    const [preview, setPreview] = useState<TemplatePreview | null>(null);
    const errors: Partial<Record<string, string>> = form.errors;
    const file = form.data.template;
    const adl = form.data.adl;

    useEffect(() => {
        let current = true;
        if (file === null) setPreview(null);
        else
            void file.text().then((text) => {
                if (current) setPreview(previewTemplate(text, adl));
            });
        return () => {
            current = false;
        };
    }, [file, adl]);

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/templates/upload', { forceFormData: true });
    };
    const heldIds = held.state === 'read' ? held.value : null;
    const errorCode = errors.template ?? errors.adl;

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <div className="flex flex-wrap items-start gap-6">
                    <Card className="min-w-0 flex-[3_1_30rem]">
                        <CardContent>
                            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                                <RefusalAlert code={errors.cdr} />
                                <SegmentedChoice
                                    label={t.format}
                                    name="adl"
                                    choices={[
                                        { value: '1.4', label: 'ADL 1.4' },
                                        { value: '2', label: 'ADL 2' },
                                    ]}
                                    value={adl}
                                    onChange={(value) => form.setData('adl', value as Adl)}
                                />
                                <FileDropzone
                                    label={t.file}
                                    description={adl === '1.4' ? t.fileLine14 : t.fileLine2}
                                    accept={ACCEPT[adl]}
                                    name="template"
                                    file={file}
                                    onChange={(chosen) =>
                                        form.setData((data) => ({ template: chosen, adl: releaseOf(chosen, data.adl) }))
                                    }
                                    error={errorCode ? t.errors[errorCode] : undefined}
                                />
                                {preview ? (
                                    <div className="flex flex-col gap-3">
                                        <div className="flex flex-wrap items-center gap-2">
                                            <code className="font-mono text-sm font-medium">
                                                {preview.templateId ?? t.noId}
                                            </code>
                                            <StatusBadge tone={preview.templateId ? 'ok' : 'warn'}>
                                                {preview.templateId ? t.parsed : t.unparsed}
                                            </StatusBadge>
                                        </div>
                                        {preview.archetypes.length > 0 ? (
                                            <Table>
                                                <TableCaption className="sr-only">{t.caption}</TableCaption>
                                                <TableHeader>
                                                    <TableRow>
                                                        <TableHead>{t.archetype}</TableHead>
                                                        <TableHead>{t.here}</TableHead>
                                                    </TableRow>
                                                </TableHeader>
                                                <TableBody>
                                                    {preview.archetypes.map((archetype) => {
                                                        const here = heldIds?.some((id) =>
                                                            sameArchetype(id, archetype),
                                                        );
                                                        return (
                                                            <TableRow key={archetype}>
                                                                <TableCell className="font-mono text-sm">
                                                                    {archetype}
                                                                </TableCell>
                                                                <TableCell>
                                                                    {here === undefined ? (
                                                                        <span className="text-muted-foreground">
                                                                            {t.unknown}
                                                                        </span>
                                                                    ) : (
                                                                        <StatusBadge tone={here ? 'ok' : 'neutral'}>
                                                                            {here ? t.yes : t.no}
                                                                        </StatusBadge>
                                                                    )}
                                                                </TableCell>
                                                            </TableRow>
                                                        );
                                                    })}
                                                </TableBody>
                                            </Table>
                                        ) : null}
                                        {held.state === 'failed' ? <FailureNote failure={held.failure} /> : null}
                                    </div>
                                ) : null}
                                <div className="flex flex-wrap justify-end gap-2">
                                    <Link href="/templates" className={buttonVariants({ variant: 'outline' })}>
                                        {t.cancel}
                                    </Link>
                                    <Button type="submit" disabled={file === null || form.processing}>
                                        {t.upload}
                                    </Button>
                                </div>
                            </form>
                        </CardContent>
                    </Card>
                    <Card className="min-w-0 flex-[2_1_18rem]">
                        <CardHeader>
                            <CardTitle>
                                <h2>{t.how}</h2>
                            </CardTitle>
                        </CardHeader>
                        <CardContent className="text-muted-foreground flex flex-col gap-3 text-sm">
                            <p>{t.howValidated}</p>
                            <p>{t.howAudited}</p>
                        </CardContent>
                    </Card>
                </div>
            </div>
        </>
    );
}

TemplateUpload.layout = (): FrameProps => ({
    crumbs: [{ nav: 'definitions' }, { nav: 'templates', href: '/templates' }, { nav: 'uploadTemplate' }],
});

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
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { type FormEvent, type ReactNode, useEffect, useState } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { Adl } from '@/types/view';

/** The words of an upload form. */
type Words = {
    title: string;
    line: string;
    format: string;
    file: string;
    fileLine14: string;
    fileLine2: string;
    upload: string;
    cancel: string;
    how: string;
    errors: Record<string, string>;
};

/** What a page says of its definition files. */
type Kind = {
    /** The page the form is on and posts to. */
    action: string;
    /** The list Cancel goes back to. */
    list: string;
    /** The endings of each release's files. */
    endings: Record<Adl, readonly string[]>;
    /** The media types a file picker takes beside the endings. */
    media: Record<Adl, string>;
};

/** The release a file's name says, or `kept` when it says none. */
function releaseOf(file: File | null, endings: Kind['endings'], kept: Adl): Adl {
    const name = file?.name.toLowerCase() ?? '';
    const said = (['1.4', '2'] as const).filter((adl) => endings[adl].some((ending) => name.endsWith(ending)));
    return said.length === 1 && said[0] !== undefined ? said[0] : kept;
}

/**
 * The upload of one definition file: its release, the file, what the browser reads from it before
 * anything is sent, and what the CDR does with it.
 */
export function UploadForm({
    kind,
    limit,
    words: t,
    steps,
    preview,
}: Readonly<{
    kind: Kind;
    /** The largest file the viewer takes, in bytes (`handlers::upload::LIMIT`). */
    limit: number;
    words: Words;
    /** What happens to the file of the chosen release, each a paragraph. */
    steps: (adl: Adl) => readonly string[];
    /** The preview of the file's text, and whether the CDR refused the file. */
    preview: (text: string, adl: Adl, refused: boolean) => ReactNode;
}>) {
    const shared = useViewerMessages().upload;
    const form = useForm<{ adl: Adl; file: File | null }>({ adl: '1.4', file: null });
    const [text, setText] = useState<string | null>(null);
    const errors: Partial<Record<string, string>> = form.errors;
    const { adl, file } = form.data;
    const tooLarge = file !== null && file.size > limit;
    const errorCode = tooLarge ? 'tooLarge' : (errors.file ?? errors.adl);
    const size = String(Math.floor(limit / (1024 * 1024)));
    const error = errorCode ? fill(t.errors[errorCode] ?? shared.errors[errorCode] ?? errorCode, { size }) : undefined;

    useEffect(() => {
        let current = true;
        setText(null);
        if (file !== null && file.size <= limit)
            void file.text().then((content) => {
                if (current) setText(content);
            });
        return () => {
            current = false;
        };
    }, [file, limit]);

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post(kind.action, { forceFormData: true });
    };

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <div className="flex flex-wrap items-start gap-6">
                    <Card className="min-w-0 flex-[3_1_30rem]">
                        <CardContent>
                            <form onSubmit={submit} noValidate className="flex flex-col gap-5">
                                <RefusalAlert code={errors.cdr} explain={shared.refusals} />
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
                                    description={`${adl === '1.4' ? t.fileLine14 : t.fileLine2}, ${fill(shared.limit, { size })}`}
                                    accept={[...kind.endings[adl], kind.media[adl]].join(',')}
                                    name="file"
                                    file={file}
                                    onChange={(chosen) => {
                                        form.clearErrors();
                                        form.setData((data) => ({
                                            file: chosen,
                                            adl: releaseOf(chosen, kind.endings, data.adl),
                                        }));
                                    }}
                                    error={error}
                                />
                                {errors.reason ? (
                                    <div role="alert" className="flex flex-col gap-1 text-sm">
                                        <p className="font-medium">{shared.reason}</p>
                                        <p className="break-words whitespace-pre-line">{errors.reason}</p>
                                    </div>
                                ) : null}
                                {text === null ? null : preview(text, adl, errors.file !== undefined)}
                                <div className="flex flex-wrap justify-end gap-2">
                                    <Link href={kind.list} className={buttonVariants({ variant: 'outline' })}>
                                        {t.cancel}
                                    </Link>
                                    <Button type="submit" disabled={file === null || tooLarge || form.processing}>
                                        {t.upload}
                                    </Button>
                                </div>
                            </form>
                        </CardContent>
                    </Card>
                    <Card className="min-w-0 flex-[2_1_18rem]">
                        <CardHeader>
                            <CardTitle>{t.how}</CardTitle>
                        </CardHeader>
                        <CardContent className="text-muted-foreground flex flex-col gap-3 text-sm">
                            {steps(adl).map((step) => (
                                <p key={step}>{step}</p>
                            ))}
                        </CardContent>
                    </Card>
                </div>
            </div>
        </>
    );
}

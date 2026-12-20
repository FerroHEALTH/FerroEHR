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
    Stepper,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';

/** An EHR Extract import: one file, JSON or XML, which the CDR loads as a whole new EHR. */
export default function ImportExtract() {
    const t = useViewerMessages().importExtract;
    const form = useForm<{ extract: File | null }>({ extract: null });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/patients/import', { forceFormData: true });
    };
    const fileError = errors.extract ? t.extractErrors[errors.extract] : errors.subject ? t.held : undefined;
    const chosen = form.data.extract !== null;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <div className="flex flex-wrap items-start gap-6">
                    <Card className="min-w-0 flex-[3_1_30rem]">
                        <CardContent>
                            <form onSubmit={submit} noValidate className="flex flex-col gap-4">
                                <RefusalAlert code={errors.cdr} />
                                <FileDropzone
                                    label={t.file}
                                    description={t.fileLine}
                                    accept=".json,.xml,application/json,application/xml"
                                    name="extract"
                                    file={form.data.extract}
                                    onChange={(file) => form.setData('extract', file)}
                                    error={fileError}
                                />
                                <div className="flex flex-wrap justify-end gap-2">
                                    <Link href="/patients" className={buttonVariants({ variant: 'outline' })}>
                                        {t.cancel}
                                    </Link>
                                    <Button type="submit" disabled={!chosen || form.processing}>
                                        {t.import}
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
                        <CardContent>
                            <Stepper
                                label={t.how}
                                steps={[
                                    {
                                        id: 'choose',
                                        title: t.steps.choose,
                                        detail: t.steps.chooseLine,
                                        state: chosen ? 'done' : 'current',
                                    },
                                    {
                                        id: 'import',
                                        title: t.steps.import,
                                        detail: t.steps.importLine,
                                        state: chosen ? 'current' : 'todo',
                                    },
                                    { id: 'done', title: t.steps.done, detail: t.steps.doneLine, state: 'todo' },
                                ]}
                            />
                        </CardContent>
                    </Card>
                </div>
            </div>
        </>
    );
}

ImportExtract.layout = (): FrameProps => ({
    crumbs: [{ nav: 'patients', href: '/patients' }, { nav: 'importExtract' }],
});

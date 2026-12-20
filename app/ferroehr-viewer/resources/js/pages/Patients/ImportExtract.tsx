// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardAction,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    FileDropzone,
    PageHeader,
    StatusBadge,
    Stepper,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';

/** What the CDR's dry run of the import found (`views::import::Check`). */
type Check = {
    compositions: number;
    refusal: 'malformed' | 'held' | 'refused' | null;
    missingTemplates: string[];
    invalid: number;
};

/** One row of the check table: what was checked and, when it failed, what the CDR found. */
type Row = { id: string; check: string; failed: string | null };

/**
 * An EHR Extract import: one file, JSON or XML, which the CDR first checks without writing and
 * then loads as a whole new EHR.
 */
export default function ImportExtract({ check }: Readonly<{ check?: Check }>) {
    const t = useViewerMessages().importExtract;
    const { number } = useFormat();
    const form = useForm<{ extract: File | null }>({ extract: null });
    // The file the shown check is for; a different file needs its own check before the import.
    const [checkedFile, setCheckedFile] = useState<File | null>(null);
    const errors: Partial<Record<string, string>> = form.errors;
    const chosen = form.data.extract !== null;
    const current = check !== undefined && checkedFile !== null && checkedFile === form.data.extract;

    const runCheck = (event: FormEvent) => {
        event.preventDefault();
        const file = form.data.extract;
        form.post('/patients/import/check', {
            forceFormData: true,
            preserveState: true,
            preserveScroll: true,
            onSuccess: () => setCheckedFile(file),
        });
    };
    const runImport = () => form.post('/patients/import', { forceFormData: true });

    const rows: Row[] = check
        ? [
              {
                  id: 'parses',
                  check: t.checked.parses,
                  failed:
                      check.refusal === 'malformed'
                          ? t.checked.fail
                          : check.refusal === 'refused'
                            ? t.checked.refused
                            : null,
              },
              { id: 'held', check: t.checked.notHeld, failed: check.refusal === 'held' ? t.checked.fail : null },
              {
                  id: 'templates',
                  check: t.checked.templates,
                  failed:
                      check.missingTemplates.length > 0
                          ? check.missingTemplates.map((template) => fill(t.checked.missing, { template })).join(', ')
                          : null,
              },
              {
                  id: 'valid',
                  check: t.checked.valid,
                  failed: check.invalid > 0 ? fill(t.checked.invalid, { count: number(check.invalid) }) : null,
              },
          ]
        : [];
    const passed = rows.filter((row) => row.failed === null).length;
    const importable = current && passed === rows.length;
    const fileError = errors.extract ? t.extractErrors[errors.extract] : errors.subject ? t.held : undefined;

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <div className="flex flex-wrap items-start gap-6">
                    <div className="flex min-w-0 flex-[3_1_30rem] flex-col gap-6">
                        <Card>
                            <CardContent>
                                <form onSubmit={runCheck} noValidate className="flex flex-col gap-4">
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
                                    {check !== undefined && checkedFile !== null && !current ? (
                                        <p className="text-muted-foreground text-sm">{t.checked.again}</p>
                                    ) : null}
                                    <div className="flex flex-wrap justify-end gap-2">
                                        <Link href="/patients" className={buttonVariants({ variant: 'outline' })}>
                                            {t.cancel}
                                        </Link>
                                        {current ? (
                                            <Button
                                                type="button"
                                                onClick={runImport}
                                                disabled={!importable || form.processing}
                                            >
                                                {fill(t.importCompositions, { count: number(check.compositions) })}
                                            </Button>
                                        ) : (
                                            <Button type="submit" disabled={!chosen || form.processing}>
                                                {t.check}
                                            </Button>
                                        )}
                                    </div>
                                </form>
                            </CardContent>
                        </Card>
                        {current ? (
                            <Card>
                                <CardHeader>
                                    <CardTitle>
                                        <h2>{t.checked.title}</h2>
                                    </CardTitle>
                                    <CardDescription>
                                        {fill(t.checked.compositions, { count: number(check.compositions) })}
                                    </CardDescription>
                                    <CardAction>
                                        <StatusBadge tone={passed === rows.length ? 'ok' : 'warn'}>
                                            {fill(t.checked.passed, {
                                                passed: number(passed),
                                                total: number(rows.length),
                                            })}
                                        </StatusBadge>
                                    </CardAction>
                                </CardHeader>
                                <CardContent>
                                    <Table>
                                        <TableCaption className="sr-only">{t.checked.caption}</TableCaption>
                                        <TableHeader>
                                            <TableRow>
                                                <TableHead>{t.checked.check}</TableHead>
                                                <TableHead>{t.checked.result}</TableHead>
                                            </TableRow>
                                        </TableHeader>
                                        <TableBody>
                                            {rows.map((row) => (
                                                <TableRow key={row.id}>
                                                    <TableCell className="whitespace-normal">{row.check}</TableCell>
                                                    <TableCell className="whitespace-normal">
                                                        <StatusBadge tone={row.failed === null ? 'ok' : 'bad'}>
                                                            {row.failed ?? t.checked.pass}
                                                        </StatusBadge>
                                                    </TableCell>
                                                </TableRow>
                                            ))}
                                        </TableBody>
                                    </Table>
                                </CardContent>
                            </Card>
                        ) : null}
                    </div>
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
                                        id: 'check',
                                        title: t.steps.check,
                                        detail: t.steps.checkLine,
                                        state: current
                                            ? importable
                                                ? 'done'
                                                : 'failed'
                                            : form.processing
                                              ? 'current'
                                              : 'todo',
                                    },
                                    {
                                        id: 'import',
                                        title: t.steps.import,
                                        detail: t.steps.importLine,
                                        state: importable && form.processing ? 'current' : 'todo',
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

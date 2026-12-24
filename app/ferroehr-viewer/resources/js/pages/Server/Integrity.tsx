// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    PageHeader,
    RadioGroup,
    RadioGroupItem,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { ShieldCheckIcon } from 'lucide-react';
import { useState } from 'react';

import { Fact } from '@/components/Fact';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The CDR's integrity sweep report (`cdr::integrity::Report`). */
type IntegrityReport = {
    checked: number;
    withBody: number;
    mismatchCount: number;
    mismatches: { object: string; version: number; kind: string; defect: string }[];
    truncated: boolean;
    elapsedMs: number;
};

/** The page's props (`handlers::integrity`). */
type Props = { report: Part<IntegrityReport> | null };

/** The sweep's report: its outcome, counts and the versions whose two copies disagree. */
function Result({ report }: Readonly<{ report: IntegrityReport }>) {
    const t = useViewerMessages().serverIntegrity;
    const { number, duration } = useFormat();
    return (
        <div className="flex flex-col gap-4">
            <dl>
                <Fact term={t.result}>
                    {report.checked === 0 ? (
                        <StatusBadge tone="neutral">{t.nothing}</StatusBadge>
                    ) : (
                        <StatusBadge tone={report.mismatchCount === 0 ? 'ok' : 'bad'}>
                            {report.mismatchCount === 0 ? t.passed : t.failed}
                        </StatusBadge>
                    )}
                </Fact>
                <Fact term={t.checked}>
                    <span className="tabular-nums">{number(report.checked)}</span>
                </Fact>
                <Fact term={t.withBody}>
                    <span className="tabular-nums">{number(report.withBody)}</span>
                </Fact>
                <Fact term={t.mismatches}>
                    <span className="tabular-nums">{number(report.mismatchCount)}</span>
                </Fact>
                <Fact term={t.took}>
                    {report.elapsedMs < 1000
                        ? `${number(report.elapsedMs)} ms`
                        : duration(Math.floor(report.elapsedMs / 1000))}
                </Fact>
            </dl>
            {report.checked === 0 ? <p className="text-muted-foreground text-sm">{t.nothingLine}</p> : null}
            {report.mismatches.length > 0 ? (
                <Table>
                    <TableHeader>
                        <TableRow>
                            <TableHead>{t.object}</TableHead>
                            <TableHead phone="under" className="text-right">
                                {t.version}
                            </TableHead>
                            <TableHead phone="under">{t.kind}</TableHead>
                            <TableHead>{t.defect}</TableHead>
                        </TableRow>
                    </TableHeader>
                    <TableBody>
                        {report.mismatches.map((mismatch) => (
                            <TableRow key={`${mismatch.object}-${String(mismatch.version)}`}>
                                <TableCell
                                    under={[
                                        {
                                            label: t.version,
                                            value: (
                                                <>
                                                    <span aria-hidden="true">{t.version} </span>
                                                    {mismatch.version}
                                                </>
                                            ),
                                        },
                                        { label: t.kind, value: mismatch.kind },
                                    ]}
                                >
                                    <code className="font-mono text-xs">{mismatch.object}</code>
                                </TableCell>
                                <TableCell phone="under" className="text-right tabular-nums">
                                    {mismatch.version}
                                </TableCell>
                                <TableCell phone="under">{mismatch.kind}</TableCell>
                                <TableCell oneLine>
                                    <code className="font-mono text-xs">{mismatch.defect}</code>
                                </TableCell>
                            </TableRow>
                        ))}
                    </TableBody>
                </Table>
            ) : null}
            {report.truncated ? (
                <p className="text-muted-foreground text-sm">
                    {t.truncated(report.mismatches.length, report.mismatchCount)}
                </p>
            ) : null}
        </div>
    );
}

/**
 * The integrity page: Verify now runs the CDR's sweep over every stored version or one EHR's, and the
 * page draws the report the CDR answers.
 */
export default function Integrity({ report }: Readonly<Props>) {
    const t = useViewerMessages().serverIntegrity;
    const form = useForm({ ehr: '' });
    const [scope, setScope] = useState<'everything' | 'ehr'>('everything');
    const verify = () => {
        form.transform((data) => ({ ehr: scope === 'ehr' ? data.ehr : '' }));
        form.post('/server/integrity', { preserveState: true, preserveScroll: true });
    };
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                <div className="grid gap-6 lg:grid-cols-[minmax(0,20rem)_minmax(0,1fr)]">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.scope}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            <form
                                onSubmit={(event) => {
                                    event.preventDefault();
                                    verify();
                                }}
                            >
                                <FieldGroup>
                                    <RadioGroup
                                        value={scope}
                                        onValueChange={(value) => setScope(value === 'ehr' ? 'ehr' : 'everything')}
                                    >
                                        <Field orientation="horizontal">
                                            <RadioGroupItem id="scope-everything" value="everything" />
                                            <FieldLabel htmlFor="scope-everything">{t.everything}</FieldLabel>
                                        </Field>
                                        <Field orientation="horizontal">
                                            <RadioGroupItem id="scope-ehr" value="ehr" />
                                            <FieldLabel htmlFor="scope-ehr">{t.oneEhr}</FieldLabel>
                                        </Field>
                                    </RadioGroup>
                                    {scope === 'ehr' ? (
                                        <Field data-invalid={form.errors.ehr ? true : undefined}>
                                            <FieldLabel htmlFor="integrity-ehr">{t.ehr}</FieldLabel>
                                            <Input
                                                id="integrity-ehr"
                                                value={form.data.ehr}
                                                onChange={(event) => form.setData('ehr', event.target.value)}
                                                autoComplete="off"
                                                spellCheck={false}
                                                required
                                                aria-invalid={form.errors.ehr ? true : undefined}
                                            />
                                            {form.errors.ehr ? <FieldError>{t.ehrError}</FieldError> : null}
                                        </Field>
                                    ) : null}
                                    <Button type="submit" disabled={form.processing}>
                                        <ShieldCheckIcon aria-hidden="true" />
                                        {t.verify}
                                    </Button>
                                </FieldGroup>
                            </form>
                        </CardContent>
                    </Card>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.result}</CardTitle>
                        </CardHeader>
                        <CardContent>
                            {report === null ? (
                                <p className="text-muted-foreground text-sm">{t.notRun}</p>
                            ) : report.state === 'failed' ? (
                                <FailureNote failure={report.failure} />
                            ) : (
                                <Result report={report.value} />
                            )}
                        </CardContent>
                    </Card>
                </div>
                <p className="text-muted-foreground text-sm">{t.note}</p>
            </div>
        </>
    );
}

Integrity.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverIntegrity' }] });

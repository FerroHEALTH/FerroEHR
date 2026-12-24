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
import { Head } from '@inertiajs/react';
import { ShieldCheckIcon } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';

import { Fact } from '@/components/Fact';
import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { runSweep, type Sweep } from '@/lib/integrity';
import type { FrameProps } from '@/types/global';

/** The outcome of a sweep: still running, stopped before its end, mismatches found, nothing to check, or passed. */
function Outcome({ sweep }: Readonly<{ sweep: Sweep }>) {
    const t = useViewerMessages().serverIntegrity;
    if (sweep.end === 'running') return <StatusBadge tone="neutral">{t.running}</StatusBadge>;
    if (sweep.end === 'stopped') return <StatusBadge tone="warn">{t.stopped}</StatusBadge>;
    if (sweep.mismatchCount > 0) return <StatusBadge tone="bad">{t.failed}</StatusBadge>;
    if (sweep.checked === 0) return <StatusBadge tone="neutral">{t.nothing}</StatusBadge>;
    return <StatusBadge tone="ok">{t.passed}</StatusBadge>;
}

/** A sweep as it stands: its outcome, its counts and the versions whose two copies disagree. */
function Result({ sweep }: Readonly<{ sweep: Sweep }>) {
    const t = useViewerMessages().serverIntegrity;
    const { number, duration } = useFormat();
    const report = typeof sweep.end === 'object' && 'report' in sweep.end ? sweep.end.report : null;
    return (
        <div className="flex flex-col gap-4">
            <dl>
                <Fact term={t.result}>
                    <span role="status">
                        <Outcome sweep={sweep} />
                    </span>
                </Fact>
                <Fact term={t.checked}>
                    <span className="tabular-nums">{number(sweep.checked)}</span>
                </Fact>
                <Fact term={t.mismatches}>
                    <span className="tabular-nums">{number(sweep.mismatchCount)}</span>
                </Fact>
                {report === null ? null : (
                    <>
                        <Fact term={t.withBody}>
                            <span className="tabular-nums">{number(report.withBody)}</span>
                        </Fact>
                        <Fact term={t.took}>
                            {report.elapsedMs < 1000
                                ? `${number(report.elapsedMs)} ms`
                                : duration(Math.floor(report.elapsedMs / 1000))}
                        </Fact>
                    </>
                )}
            </dl>
            {sweep.end === 'stopped' ? <p className="text-sm">{t.stoppedLine}</p> : null}
            {report?.checked === 0 ? <p className="text-muted-foreground text-sm">{t.nothingLine}</p> : null}
            {sweep.mismatches.length > 0 ? (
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
                        {sweep.mismatches.map((mismatch) => (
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
            {sweep.mismatchCount > sweep.mismatches.length ? (
                <p className="text-muted-foreground text-sm">
                    {t.truncated(sweep.mismatches.length, sweep.mismatchCount)}
                </p>
            ) : null}
        </div>
    );
}

/**
 * The integrity page: Verify now runs the CDR's sweep over every stored version or one EHR's, and the
 * page draws it as it runs.
 */
export default function Integrity() {
    const t = useViewerMessages().serverIntegrity;
    const [scope, setScope] = useState<'everything' | 'ehr'>('everything');
    const [ehr, setEhr] = useState('');
    const [refused, setRefused] = useState(false);
    const [sweep, setSweep] = useState<Sweep | null>(null);
    const running = sweep?.end === 'running';
    const atWork = useRef<AbortController | null>(null);
    // The CDR sweeps for as long as somebody reads its answer, so a page that goes ends it.
    useEffect(() => () => atWork.current?.abort(), []);
    const verify = async () => {
        setRefused(false);
        atWork.current = new AbortController();
        if (await runSweep(scope === 'ehr' ? ehr : '', setSweep, atWork.current.signal)) return;
        setRefused(true);
        setSweep(null);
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
                                    void verify();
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
                                        <Field data-invalid={refused ? true : undefined}>
                                            <FieldLabel htmlFor="integrity-ehr">{t.ehr}</FieldLabel>
                                            <Input
                                                id="integrity-ehr"
                                                value={ehr}
                                                onChange={(event) => setEhr(event.target.value)}
                                                autoComplete="off"
                                                spellCheck={false}
                                                required
                                                aria-invalid={refused ? true : undefined}
                                            />
                                            {refused ? <FieldError>{t.ehrError}</FieldError> : null}
                                        </Field>
                                    ) : null}
                                    <Button type="submit" disabled={running}>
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
                            {sweep === null ? (
                                <p className="text-muted-foreground text-sm">{t.notRun}</p>
                            ) : typeof sweep.end === 'object' && 'failure' in sweep.end ? (
                                <FailureNote failure={sweep.end.failure} />
                            ) : (
                                <Result sweep={sweep} />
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

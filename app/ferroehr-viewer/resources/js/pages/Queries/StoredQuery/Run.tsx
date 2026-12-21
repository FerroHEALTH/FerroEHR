// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldContent,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    FieldLegend,
    FieldSet,
    Input,
    LoggedNote,
    RadioGroup,
    RadioGroupItem,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { ChevronLeftIcon, ChevronRightIcon, PlayIcon } from 'lucide-react';
import type { FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { AqlText } from '@/components/AqlText';
import { StoredQueryHeader, storedCrumbs } from '@/components/StoredQueryHeader';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { storedHref } from '@/lib/stored';
import type { FrameProps } from '@/types/global';
import type { Part, StoredDetail, StoredRan, StoredRevision } from '@/types/view';

/** The page's props (`handlers::stored::run_form` and `handlers::stored::run`). */
type Props = { query: Part<StoredDetail>; run: Part<StoredRan> | null; picked: string | null };

/** Which version a run asks for (`handlers::stored::Mode`). */
type Mode = 'latest' | 'prefix' | 'exact';

/** The version of `versions` (highest first) a run in `mode` with `version` reaches, if any. */
function reached(versions: readonly StoredRevision[], mode: Mode, version: string): StoredRevision | undefined {
    if (mode === 'latest') return versions[0];
    const wanted = version.trim();
    if (mode === 'exact') return versions.find((revision) => revision.version === wanted);
    return versions.find((revision) => revision.version.startsWith(`${wanted}.`));
}

/** A cell of a result row: text as written, a number in the reader's locale, anything else as JSON. */
function Cell({ value }: Readonly<{ value: unknown }>) {
    const { number } = useFormat();
    if (value === null || value === undefined) return <span className="text-muted-foreground">-</span>;
    if (typeof value === 'number') return <span className="tabular-nums">{number(value)}</span>;
    if (typeof value === 'string' || typeof value === 'boolean') return <>{String(value)}</>;
    return <code className="font-mono text-xs break-all">{JSON.stringify(value)}</code>;
}

/**
 * A run of a stored query: which version runs, a value for each of its parameters, the AQL that runs,
 * and one page of the rows the CDR answered. The values travel in the POST body, never an address.
 */
export default function StoredQueryRun({ query, run, picked }: Readonly<Props>) {
    const t = useViewerMessages().stored;
    const locale = useLocale();
    const { number } = useFormat();
    const versions = query.state === 'read' ? query.value.versions : [];
    const qualified = query.state === 'read' ? query.value.qualified : '';
    const form = useForm<{ mode: Mode; version: string; parameters: Record<string, string>; page: number }>({
        mode: picked === null ? 'latest' : 'exact',
        version: picked ?? '',
        parameters: {},
        page: 0,
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const shown = reached(versions, form.data.mode, form.data.version) ?? versions[0];
    const send = (page: number) => {
        form.transform((data) => ({ ...data, page }));
        form.post(storedHref(qualified, 'run'), { preserveState: true, preserveScroll: true });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        send(0);
    };
    const modes: { value: Mode; label: string; line: string }[] = [
        { value: 'latest', label: t.latest, line: t.latestLine },
        { value: 'prefix', label: t.prefix, line: t.prefixLine },
        { value: 'exact', label: t.exact, line: t.exactLine },
    ];
    const ran = run?.state === 'read' ? run.value : null;
    return (
        <>
            <Head title={query.state === 'read' ? query.value.name : t.title} />
            <div className="flex flex-col gap-6">
                <StoredQueryHeader
                    query={query}
                    active="run"
                    primary={
                        <Button type="submit" form="run" disabled={form.processing || query.state !== 'read'}>
                            <PlayIcon aria-hidden="true" />
                            {t.run}
                        </Button>
                    }
                />
                {query.state === 'read' ? (
                    <div className="grid gap-6 lg:grid-cols-2">
                        <Card>
                            <CardContent>
                                <form id="run" onSubmit={submit} noValidate>
                                    <FieldGroup>
                                        <FieldSet>
                                            <FieldLegend variant="label">{t.whichVersion}</FieldLegend>
                                            <RadioGroup
                                                value={form.data.mode}
                                                onValueChange={(value) => form.setData('mode', value as Mode)}
                                                className="grid gap-3 sm:grid-cols-3"
                                            >
                                                {modes.map((mode) => (
                                                    <FieldLabel key={mode.value} htmlFor={`mode-${mode.value}`}>
                                                        <Field orientation="horizontal">
                                                            <RadioGroupItem
                                                                value={mode.value}
                                                                id={`mode-${mode.value}`}
                                                            />
                                                            <FieldContent>
                                                                <span className="font-medium">{mode.label}</span>
                                                                <FieldDescription>{mode.line}</FieldDescription>
                                                            </FieldContent>
                                                        </Field>
                                                    </FieldLabel>
                                                ))}
                                            </RadioGroup>
                                        </FieldSet>
                                        {form.data.mode === 'latest' ? null : (
                                            <Field data-invalid={errors.version ? true : undefined}>
                                                <FieldLabel htmlFor="version">{t.version}</FieldLabel>
                                                <Input
                                                    id="version"
                                                    className="max-w-40 font-mono"
                                                    autoComplete="off"
                                                    placeholder={
                                                        form.data.mode === 'exact' ? t.exactHint : t.prefixHint
                                                    }
                                                    aria-invalid={errors.version ? true : undefined}
                                                    value={form.data.version}
                                                    onChange={(event) => form.setData('version', event.target.value)}
                                                />
                                                {errors.version ? (
                                                    <FieldError>{t.errors[errors.version]}</FieldError>
                                                ) : null}
                                            </Field>
                                        )}
                                        <FieldSet>
                                            <FieldLegend variant="label">{t.parameters}</FieldLegend>
                                            {(shown?.parameters ?? []).length === 0 ? (
                                                <FieldDescription>{t.noParameters}</FieldDescription>
                                            ) : (
                                                <div className="grid gap-4 sm:grid-cols-2">
                                                    {(shown?.parameters ?? []).map((name) => (
                                                        <Field key={name}>
                                                            <FieldLabel
                                                                htmlFor={`parameter-${name}`}
                                                                className="font-mono"
                                                            >
                                                                ${name}
                                                            </FieldLabel>
                                                            <Input
                                                                id={`parameter-${name}`}
                                                                className="font-mono"
                                                                autoComplete="off"
                                                                aria-label={fill(t.parameter, { name })}
                                                                value={form.data.parameters[name] ?? ''}
                                                                onChange={(event) =>
                                                                    form.setData('parameters', {
                                                                        ...form.data.parameters,
                                                                        [name]: event.target.value,
                                                                    })
                                                                }
                                                            />
                                                        </Field>
                                                    ))}
                                                </div>
                                            )}
                                        </FieldSet>
                                        <LoggedNote>{t.logged}</LoggedNote>
                                    </FieldGroup>
                                </form>
                            </CardContent>
                        </Card>
                        <Card>
                            <CardHeader>
                                <CardTitle>{shown ? fill(t.aqlOf, { version: shown.version }) : t.aql}</CardTitle>
                            </CardHeader>
                            <CardContent>
                                <AqlText label={shown ? fill(t.aqlOf, { version: shown.version }) : t.aql}>
                                    {shown?.aql ?? ''}
                                </AqlText>
                            </CardContent>
                        </Card>
                    </div>
                ) : null}
                <section aria-labelledby="results" className="flex flex-col gap-3">
                    <div className="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                        <h2 id="results" className="text-lg font-semibold">
                            {t.results}
                        </h2>
                        {ran ? (
                            <span className="text-muted-foreground text-sm">
                                {fill(t.ranMeta, {
                                    rows: counted(locale, ran.rows.length, t.rows, number(ran.rows.length)),
                                    page: number(ran.page + 1),
                                })}
                            </span>
                        ) : null}
                        {ran ? (
                            <code className="text-muted-foreground font-mono text-xs sm:ml-auto">{ran.request}</code>
                        ) : null}
                    </div>
                    {run === null ? (
                        <p className="text-muted-foreground text-sm">{t.notRun}</p>
                    ) : run.state === 'failed' ? (
                        <FailureNote failure={run.failure} />
                    ) : run.value.rows.length === 0 ? (
                        <p className="text-muted-foreground text-sm">{t.noRows}</p>
                    ) : (
                        <Card>
                            <CardContent>
                                <Table>
                                    <TableHeader>
                                        <TableRow>
                                            {run.value.columns.map((column) => (
                                                <TableHead key={column}>{column}</TableHead>
                                            ))}
                                        </TableRow>
                                    </TableHeader>
                                    <TableBody>
                                        {run.value.rows.map((row, index) => (
                                            <TableRow key={`${String(run.value.page)}:${String(index)}`}>
                                                {row.map((value, column) => (
                                                    <TableCell key={run.value.columns[column] ?? String(column)}>
                                                        <Cell value={value} />
                                                    </TableCell>
                                                ))}
                                            </TableRow>
                                        ))}
                                    </TableBody>
                                </Table>
                            </CardContent>
                        </Card>
                    )}
                    {ran && (ran.page > 0 || ran.more) ? (
                        <div className="flex justify-end gap-2">
                            <Button
                                variant="outline"
                                size="icon"
                                aria-label={t.previous}
                                disabled={ran.page === 0 || form.processing}
                                onClick={() => send(ran.page - 1)}
                            >
                                <ChevronLeftIcon aria-hidden="true" />
                            </Button>
                            <Button
                                variant="outline"
                                size="icon"
                                aria-label={t.next}
                                disabled={!ran.more || form.processing}
                                onClick={() => send(ran.page + 1)}
                            >
                                <ChevronRightIcon aria-hidden="true" />
                            </Button>
                        </div>
                    ) : null}
                </section>
            </div>
        </>
    );
}

StoredQueryRun.layout = (props: Props): FrameProps => storedCrumbs(props.query);

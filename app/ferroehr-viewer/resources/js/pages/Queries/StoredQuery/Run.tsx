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
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { PlayIcon } from 'lucide-react';
import type { FormEvent } from 'react';

import { AqlText } from '@/components/AqlText';
import { QueryResult } from '@/components/QueryResult';
import { StoredQueryHeader, storedCrumbs } from '@/components/StoredQueryHeader';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { storedHref } from '@/lib/stored';
import { useRan } from '@/lib/use-ran';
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

/**
 * A run of a stored query: which version runs, a value for each of its parameters, the AQL that runs,
 * and one page of the rows the CDR answered. The values travel in the POST body, never an address.
 */
export default function StoredQueryRun({ query, run, picked }: Readonly<Props>) {
    const t = useViewerMessages().stored;
    const versions = query.state === 'read' ? query.value.versions : [];
    const qualified = query.state === 'read' ? query.value.qualified : '';
    const form = useForm<{ mode: Mode; version: string; parameters: Record<string, string>; page: number }>({
        mode: picked === null ? 'latest' : 'exact',
        version: picked ?? '',
        parameters: {},
        page: 0,
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const { mode, version, parameters } = form.data;
    const shown = reached(versions, mode, version);
    const typed = mode === 'latest' || version.trim() !== '';
    const now = { mode, version, parameters };
    const ran = useRan(now);
    const send = (asked: typeof now, page: number) => {
        form.transform(() => ({ ...asked, page }));
        form.post(storedHref(qualified, 'run'), {
            preserveState: true,
            preserveScroll: true,
            onSuccess: () => ran.keep(asked),
        });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (shown) send(now, 0);
    };
    const asked = ran.of;
    const refused = errors.version ?? (typed && !shown ? 'none' : undefined);
    const modes: { value: Mode; label: string; line: string }[] = [
        { value: 'latest', label: t.latest, line: t.latestLine },
        { value: 'prefix', label: t.prefix, line: t.prefixLine },
        { value: 'exact', label: t.exact, line: t.exactLine },
    ];
    return (
        <>
            <Head title={query.state === 'read' ? query.value.name : t.title} />
            <div className="flex flex-col gap-6">
                <StoredQueryHeader
                    query={query}
                    active="run"
                    primary={
                        <Button type="submit" form="run" disabled={form.processing || !shown}>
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
                                            <Field data-invalid={refused ? true : undefined}>
                                                <FieldLabel htmlFor="version">{t.version}</FieldLabel>
                                                <Input
                                                    id="version"
                                                    className="max-w-40 font-mono"
                                                    autoComplete="off"
                                                    placeholder={
                                                        form.data.mode === 'exact' ? t.exactHint : t.prefixHint
                                                    }
                                                    aria-invalid={refused ? true : undefined}
                                                    value={form.data.version}
                                                    onChange={(event) => form.setData('version', event.target.value)}
                                                />
                                                {refused ? <FieldError>{t.errors[refused]}</FieldError> : null}
                                            </Field>
                                        )}
                                        {shown ? (
                                            <FieldSet>
                                                <FieldLegend variant="label">{t.parameters}</FieldLegend>
                                                {shown.parameters.length === 0 ? (
                                                    <FieldDescription>{t.noParameters}</FieldDescription>
                                                ) : (
                                                    <div className="grid gap-4 sm:grid-cols-2">
                                                        {shown.parameters.map((name) => (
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
                                        ) : null}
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
                                {shown ? (
                                    <AqlText label={fill(t.aqlOf, { version: shown.version })}>{shown.aql}</AqlText>
                                ) : (
                                    <p className="text-muted-foreground text-sm">
                                        {typed ? t.errors.none : t.whichFirst}
                                    </p>
                                )}
                            </CardContent>
                        </Card>
                    </div>
                ) : null}
                <QueryResult
                    run={run}
                    notRun={t.notRun}
                    changed={ran.changed}
                    busy={form.processing}
                    exported={asked && { action: storedHref(qualified, 'export'), run: asked }}
                    onPage={asked && ((page) => send(asked, page))}
                />
            </div>
        </>
    );
}

StoredQueryRun.layout = (props: Props): FrameProps => storedCrumbs(props.query);

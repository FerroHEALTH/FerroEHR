// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    Field,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    LoggedNote,
    PageHeader,
    plural,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { CircleAlertIcon, CircleCheckIcon, PlayIcon, SaveIcon } from 'lucide-react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { QueryResult } from '@/components/QueryResult';
import { useViewerMessages } from '@/lang';
import { checkAql } from '@/lib/aql';
import { counted, fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { AqlChecked, NamedPatient, Part, StoredRan } from '@/types/view';

/** The page's props (`handlers::aql::show` and `handlers::aql::run`). */
type Props = {
    aql: string;
    checked: AqlChecked;
    run: Part<StoredRan> | null;
    patients: Part<NamedPatient[]> | null;
};

/** The pause after the last keystroke before the text is checked again. */
const SETTLE_MS = 300;

/** The AQL with a gutter of line numbers, as one scrolling editor. */
function Editor({
    value,
    invalid,
    onChange,
}: Readonly<{ value: string; invalid: boolean; onChange: (value: string) => void }>) {
    const t = useViewerMessages().query;
    const gutter = useRef<HTMLDivElement>(null);
    const lines = Math.max(value.split('\n').length, 8);
    return (
        <div className="bg-background flex max-h-[28rem] min-h-48 overflow-hidden rounded-md border font-mono text-sm leading-6">
            <div
                ref={gutter}
                aria-hidden="true"
                className="text-muted-foreground bg-muted/50 overflow-hidden border-r px-3 py-2 text-right tabular-nums select-none"
            >
                {Array.from({ length: lines }, (_, index) => (
                    <div key={index}>{index + 1}</div>
                ))}
            </div>
            <textarea
                aria-label={t.editor}
                aria-invalid={invalid}
                spellCheck={false}
                autoCapitalize="off"
                autoComplete="off"
                placeholder={t.placeholder}
                value={value}
                rows={lines}
                onChange={(event) => onChange(event.target.value)}
                onScroll={(event) => {
                    if (gutter.current) gutter.current.scrollTop = event.currentTarget.scrollTop;
                }}
                className="placeholder:text-muted-foreground flex-1 resize-none overflow-auto bg-transparent px-3 py-2 whitespace-pre outline-none"
            />
        </div>
    );
}

/** The line under the editor: valid with its parameters, or each place the text leaves the grammar. */
function Status({ aql, checked }: Readonly<{ aql: string; checked: AqlChecked }>) {
    const t = useViewerMessages().query;
    const locale = useLocale();
    const { number } = useFormat();
    if (aql.trim() === '') return <p className="text-muted-foreground text-sm">{t.empty}</p>;
    if (checked.diagnostics.length === 0) {
        const names = checked.parameters.map((name) => `$${name}`).join(', ');
        return (
            <p className="flex items-center gap-2 text-sm" role="status">
                <CircleCheckIcon aria-hidden="true" className="size-4 text-green-600 dark:text-green-500" />
                <span>
                    {t.valid}
                    {checked.parameters.length > 0
                        ? ` ${fill(plural(locale, checked.parameters.length, t.parametersNamed), { count: number(checked.parameters.length), names })}`
                        : ''}
                </span>
            </p>
        );
    }
    return (
        <div className="flex flex-col gap-1 text-sm" role="status">
            <p className="text-destructive flex items-center gap-2 font-medium">
                <CircleAlertIcon aria-hidden="true" className="size-4" />
                {counted(locale, checked.diagnostics.length, t.problems, number(checked.diagnostics.length))}
            </p>
            <ul className="flex flex-col gap-0.5 pl-6">
                {checked.diagnostics.map((diagnostic) => (
                    <li key={`${String(diagnostic.line)}:${String(diagnostic.column)}`}>
                        <span className="text-muted-foreground tabular-nums">
                            {fill(t.at, { line: diagnostic.line, column: diagnostic.column })}
                        </span>{' '}
                        {fill(t.faults[diagnostic.fault] ?? '', { found: diagnostic.found ?? '' })}
                    </li>
                ))}
            </ul>
        </div>
    );
}

/** The dialog that saves the AQL as a new stored query version on the CDR. */
function SaveDialog({
    aql,
    open,
    onOpenChange,
}: Readonly<{ aql: string; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().query;
    const form = useForm({ namespace: '', name: '', version: '1.0.0', aql });
    const errors: Partial<Record<string, string>> = form.errors;
    const qualified = form.data.namespace.trim()
        ? `${form.data.namespace.trim()}::${form.data.name.trim()}`
        : form.data.name.trim();
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, aql }));
        form.put('/queries/stored', { preserveScroll: true });
    };
    const message = (key: string) => {
        const code = errors[key];
        return code ? (t.errors[code] ?? code) : undefined;
    };
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <form onSubmit={submit} className="flex flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>{t.saveTitle}</DialogTitle>
                        <DialogDescription>{t.saveLine}</DialogDescription>
                    </DialogHeader>
                    <FieldGroup>
                        <Field data-invalid={errors.name ? true : undefined}>
                            <FieldLabel htmlFor="save-namespace">{t.namespace}</FieldLabel>
                            <Input
                                id="save-namespace"
                                placeholder="org.example"
                                value={form.data.namespace}
                                onChange={(event) => form.setData('namespace', event.target.value)}
                            />
                        </Field>
                        <Field data-invalid={errors.name ? true : undefined}>
                            <FieldLabel htmlFor="save-name">{t.name}</FieldLabel>
                            <Input
                                id="save-name"
                                required
                                aria-invalid={errors.name ? true : undefined}
                                value={form.data.name}
                                onChange={(event) => form.setData('name', event.target.value)}
                            />
                            <FieldError>{message('name')}</FieldError>
                        </Field>
                        <Field data-invalid={errors.version ? true : undefined}>
                            <FieldLabel htmlFor="save-version">{t.version}</FieldLabel>
                            <Input
                                id="save-version"
                                required
                                className="font-mono"
                                aria-invalid={errors.version ? true : undefined}
                                value={form.data.version}
                                onChange={(event) => form.setData('version', event.target.value)}
                            />
                            <FieldError>{message('version')}</FieldError>
                        </Field>
                    </FieldGroup>
                    {qualified ? (
                        <p className="text-muted-foreground text-sm">
                            {fill(t.savesAs, { qualified, version: form.data.version.trim() })}
                        </p>
                    ) : null}
                    <FieldError>{message('aql') ?? message('cdr')}</FieldError>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {t.saveConfirm}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

/**
 * The AQL page: an editor the CDR's own parser checks as the user writes, a value for each parameter,
 * and one page of the rows a run answered. The AQL and the values travel in POST bodies, never an
 * address. A query that is valid can be saved to the CDR as a stored query version.
 */
export default function Aql({ aql, checked, run, patients }: Readonly<Props>) {
    const t = useViewerMessages().query;
    const form = useForm<{ aql: string; parameters: Record<string, string>; page: number }>({
        aql,
        parameters: {},
        page: 0,
    });
    const [live, setLive] = useState<AqlChecked>(checked);
    const [saving, setSaving] = useState(false);
    const text = form.data.aql;
    useEffect(() => {
        const controller = new AbortController();
        const timer = globalThis.setTimeout(() => {
            void checkAql(text, controller.signal).then((answer) => {
                if (answer) setLive(answer);
            });
        }, SETTLE_MS);
        return () => {
            globalThis.clearTimeout(timer);
            controller.abort();
        };
    }, [text]);
    const valid = text.trim() !== '' && live.diagnostics.length === 0;
    const send = (page: number) => {
        form.transform((data) => ({ ...data, page }));
        form.post('/queries/aql', { preserveState: true, preserveScroll: true });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        send(0);
    };
    const errors: Partial<Record<string, string>> = form.errors;
    return (
        <>
            <Head title={t.title} />
            <form onSubmit={submit} className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        <Button type="button" variant="outline" disabled={!valid} onClick={() => setSaving(true)}>
                            <SaveIcon aria-hidden="true" />
                            {t.save}
                        </Button>
                    }
                    primary={
                        <Button type="submit" disabled={!valid || form.processing}>
                            <PlayIcon aria-hidden="true" />
                            {t.run}
                        </Button>
                    }
                />
                <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
                    <Card>
                        <CardHeader>
                            <CardTitle className="font-mono text-sm">{t.file}</CardTitle>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-3">
                            <Editor
                                value={text}
                                invalid={!valid && text.trim() !== ''}
                                onChange={(value) => form.setData('aql', value)}
                            />
                            <Status aql={text} checked={live} />
                            {errors.aql ? <FieldError>{t.errors[errors.aql] ?? errors.aql}</FieldError> : null}
                        </CardContent>
                    </Card>
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.parameters}</CardTitle>
                            <CardDescription>{t.bindHint}</CardDescription>
                        </CardHeader>
                        <CardContent>
                            {live.parameters.length === 0 ? (
                                <p className="text-muted-foreground text-sm">{t.noParameters}</p>
                            ) : (
                                <FieldGroup>
                                    {live.parameters.map((name) => (
                                        <Field key={name}>
                                            <FieldLabel htmlFor={`parameter-${name}`} className="font-mono">
                                                ${name}
                                            </FieldLabel>
                                            <Input
                                                id={`parameter-${name}`}
                                                aria-label={fill(t.parameter, { name })}
                                                className="font-mono"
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
                                </FieldGroup>
                            )}
                        </CardContent>
                    </Card>
                </div>
                <LoggedNote />
                <QueryResult
                    run={run}
                    patients={patients}
                    notRun={t.notRun}
                    note={live.windowed && run?.state === 'read' ? t.ownWindow : undefined}
                    busy={form.processing}
                    onPage={send}
                />
            </form>
            <SaveDialog aql={text} open={saving} onOpenChange={setSaving} />
        </>
    );
}

Aql.layout = (): FrameProps => ({ crumbs: [{ nav: 'query' }, { nav: 'aql' }] });

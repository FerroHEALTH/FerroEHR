// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardAction,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Field,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    LoggedNote,
    PageHeader,
} from '@ferrohealth/ui';
import { Head, router, useForm } from '@inertiajs/react';
import { BlocksIcon, PlayIcon, SaveIcon } from 'lucide-react';
import { useEffect, useRef, useState, type FormEvent } from 'react';

import { AqlStatus } from '@/components/AqlStatus';
import { QueryResult } from '@/components/QueryResult';
import { SaveQueryDialog } from '@/components/SaveQueryDialog';
import { useViewerMessages } from '@/lang';
import { checkAql } from '@/lib/aql';
import { handedOver, handOver, taken, type Handed } from '@/lib/build';
import { fill } from '@/lib/format';
import { useRan } from '@/lib/use-ran';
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

/**
 * The AQL page: an editor the CDR's own parser checks as the user writes, a value for each parameter,
 * and one page of the rows a run answered. The AQL and the values travel in POST bodies, never an
 * address. A query that is valid can be saved to the CDR as a stored query version.
 */
export default function Aql({ aql, checked, run, patients }: Readonly<Props>) {
    const t = useViewerMessages().query;
    const [origin] = useState<Handed | null>(() => (aql === '' ? handedOver('aql') : null));
    useEffect(taken, []);
    const form = useForm<{ aql: string; parameters: Record<string, string>; page: number }>({
        aql: origin?.aql ?? aql,
        parameters: origin?.parameters ?? {},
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
    const now = { aql: text, parameters: form.data.parameters };
    const ran = useRan(now);
    const send = (asked: typeof now, page: number) => {
        form.transform(() => ({ ...asked, page }));
        form.post('/queries/aql', {
            preserveState: true,
            preserveScroll: true,
            onSuccess: () => ran.keep(asked),
        });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        send(now, 0);
    };
    const asked = ran.of;
    const notBuilt = origin === null ? t.notBuilt : text === origin.aql ? null : t.changedByHand;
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
                            <CardDescription id="aql-origin">{notBuilt}</CardDescription>
                            <CardAction>
                                <Button
                                    type="button"
                                    variant="outline"
                                    size="sm"
                                    disabled={notBuilt !== null}
                                    aria-describedby="aql-origin"
                                    onClick={() => {
                                        if (!origin) return;
                                        handOver('build', origin);
                                        router.get('/queries/build', { template: origin.template });
                                    }}
                                >
                                    <BlocksIcon aria-hidden="true" />
                                    {t.openInBuild}
                                </Button>
                            </CardAction>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-3">
                            <Editor
                                value={text}
                                invalid={!valid && text.trim() !== ''}
                                onChange={(value) => form.setData('aql', value)}
                            />
                            <AqlStatus aql={text} checked={live} />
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
                    changed={ran.changed}
                    busy={form.processing}
                    exported={asked && { action: '/queries/export', run: asked }}
                    onPage={asked && ((page) => send(asked, page))}
                />
            </form>
            <SaveQueryDialog aql={text} open={saving} onOpenChange={setSaving} />
        </>
    );
}

Aql.layout = (): FrameProps => ({ crumbs: [{ nav: 'query' }, { nav: 'aql' }] });

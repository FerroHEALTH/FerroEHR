// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Input,
    PageHeader,
    StatusBadge,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
} from '@ferrohealth/ui';
import { Head, router, useForm, usePage } from '@inertiajs/react';
import { RotateCcwIcon } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { ManagementOff } from '@/components/ManagementOff';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { directives } from '@/lib/logging';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The CDR's log filter (`cdr::server::Loggers`). */
type Loggers = { filter: string; boot: string };

/** The page's props (`handlers::logging::show`). */
type Props = {
    /** The management endpoints the CDR has switched off, by their setting. */
    off: string[];
    loggers: Part<Loggers>;
};

/** The filter in force, one row per module, each marked configured or changed against the boot filter. */
function Levels({ loggers }: Readonly<{ loggers: Loggers }>) {
    const t = useViewerMessages().serverLogging;
    const boot = new Map(directives(loggers.boot).map((directive) => [directive.module, directive.level]));
    return (
        <Table>
            <TableHeader>
                <TableRow>
                    <TableHead>{t.module}</TableHead>
                    <TableHead>{t.level}</TableHead>
                    <TableHead>{t.state}</TableHead>
                </TableRow>
            </TableHeader>
            <TableBody>
                {directives(loggers.filter).map((directive) => {
                    const configured = boot.get(directive.module)?.toLowerCase() === directive.level.toLowerCase();
                    return (
                        <TableRow key={directive.module ?? ''}>
                            <TableCell>
                                {directive.module === null ? (
                                    <span className="text-muted-foreground">{t.everything}</span>
                                ) : (
                                    <code className="font-mono text-xs">{directive.module}</code>
                                )}
                            </TableCell>
                            <TableCell oneLine className="font-mono text-xs uppercase">
                                {directive.level}
                            </TableCell>
                            <TableCell oneLine>
                                <StatusBadge tone={configured ? 'neutral' : 'warn'}>
                                    {configured ? t.configured : t.changed}
                                </StatusBadge>
                            </TableCell>
                        </TableRow>
                    );
                })}
            </TableBody>
        </Table>
    );
}

/** The form that replaces the filter. */
function FilterForm({ filter }: Readonly<{ filter: string }>) {
    const t = useViewerMessages().serverLogging;
    const form = useForm({ filter });
    return (
        <form
            className="flex flex-col gap-3"
            onSubmit={(event) => {
                event.preventDefault();
                form.put('/server/logging', { preserveScroll: true });
            }}
        >
            <Field data-invalid={form.errors.filter ? true : undefined}>
                <FieldLabel htmlFor="logging-filter">{t.filter}</FieldLabel>
                <Input
                    id="logging-filter"
                    value={form.data.filter}
                    onChange={(event) => form.setData('filter', event.target.value)}
                    className="font-mono text-xs"
                    autoComplete="off"
                    spellCheck={false}
                    maxLength={2000}
                    required
                    aria-invalid={form.errors.filter ? true : undefined}
                />
                <FieldDescription>{t.filterLine}</FieldDescription>
                {form.errors.filter ? <FieldError>{t.filterError}</FieldError> : null}
            </Field>
            <div>
                <Button type="submit" disabled={form.processing}>
                    {t.save}
                </Button>
            </div>
        </form>
    );
}

/**
 * The logging page: the level the CDR logs at per module, marked against the filter it started with, a
 * field that replaces the filter and Reset to configured. The log lines go to the operator's log stack.
 */
export default function Logging({ off, loggers }: Readonly<Props>) {
    const t = useViewerMessages().serverLogging;
    const errors = usePage().props.errors as Partial<Record<string, string>>;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                {errors.cdr ? <RefusalAlert code={errors.cdr} /> : null}
                <ManagementOff endpoints={off} />
                {loggers.state === 'failed' ? (
                    loggers.failure.kind === 'off' ? null : (
                        <FailureNote failure={loggers.failure} />
                    )
                ) : (
                    <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(0,24rem)]">
                        <Card>
                            <CardHeader className="flex flex-row items-center justify-between gap-2">
                                <CardTitle>{t.levels}</CardTitle>
                                <Button
                                    type="button"
                                    variant="outline"
                                    size="sm"
                                    onClick={() => router.delete('/server/logging', { preserveScroll: true })}
                                >
                                    <RotateCcwIcon aria-hidden="true" />
                                    {t.reset}
                                </Button>
                            </CardHeader>
                            <CardContent>
                                <Levels loggers={loggers.value} />
                            </CardContent>
                        </Card>
                        <Card>
                            <CardContent className="flex flex-col gap-4">
                                <FilterForm key={loggers.value.filter} filter={loggers.value.filter} />
                                <div className="flex flex-col gap-1 text-sm">
                                    <span className="text-muted-foreground">{t.boot}</span>
                                    <code className="font-mono text-xs break-all">{loggers.value.boot}</code>
                                </div>
                            </CardContent>
                        </Card>
                    </div>
                )}
            </div>
        </>
    );
}

Logging.layout = (): FrameProps => ({ crumbs: [{ nav: 'server' }, { nav: 'serverLogging' }] });

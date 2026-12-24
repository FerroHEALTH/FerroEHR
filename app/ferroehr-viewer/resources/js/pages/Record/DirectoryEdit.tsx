// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DefinitionList,
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
    Field,
    FieldError,
    FieldLabel,
    Input,
    Textarea,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { ChevronLeftIcon, FolderPlusIcon, GripVerticalIcon, PlusIcon, Trash2Icon } from 'lucide-react';
import { useId, useRef, useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { StateField } from '@/components/StateField';
import { useViewerMessages } from '@/lang';
import { added, dropped, editRows, removed, stepped, type EditRow, type Step } from '@/lib/directory';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { keptStateOf } from '@/lib/lifecycle';
import type { FrameProps } from '@/types/global';
import type { DirectoryView, LifecycleStates, Part, PatientRow } from '@/types/view';

/** The page's props (`handlers::directory::edit`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    directory: Part<DirectoryView | null>;
    states: Part<LifecycleStates>;
    now: string;
};

/** The steps of a folder's menu, in the order the menu lists them. */
const steps: readonly Step[] = ['up', 'down', 'in', 'out'];

/** The editor over the folders below the root, and the reason the version is saved with. */
function Editor({
    ehrId,
    directory,
    states,
}: Readonly<{ ehrId: string; directory: DirectoryView; states: Props['states'] }>) {
    const t = useViewerMessages().directory;
    const prefix = useId();
    const next = useRef(0);
    const [dragged, setDragged] = useState<number | null>(null);
    const [over, setOver] = useState<number | null>(null);
    const form = useForm<{ version: string; folders: EditRow[]; lifecycle: string; reason: string }>({
        version: directory.version ?? '',
        folders: editRows(directory.folders),
        lifecycle: keptStateOf(states),
        reason: '',
    });
    const rows = form.data.folders;
    const errors: Partial<Record<string, string>> = form.errors;
    // An error names a row by its place, so a change of the rows takes every folder error with it.
    const change = (folders: EditRow[], corrected?: string) => {
        form.setData('folders', folders);
        const named = Object.keys(errors).filter((key) => key === 'folders' || key.startsWith('folders.'));
        const cleared = corrected === undefined ? named : named.filter((key) => key === corrected);
        if (cleared.length > 0) form.clearErrors(...(cleared as 'folders'[]));
    };
    const add = (parent?: number) => {
        next.current += 1;
        change(added(rows, `new-${next.current}`, parent));
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({
            ...data,
            folders: data.folders.map(({ key, name, depth }) => ({ key, name, depth })),
        }));
        form.put(recordHref(ehrId, 'directory'), { preserveScroll: true });
    };
    const drop = (to: number) => {
        if (dragged !== null) change(dropped(rows, dragged, to));
        setDragged(null);
        setOver(null);
    };
    const reasonError = errors.reason ? (t.reasonErrors[errors.reason] ?? errors.reason) : undefined;
    return (
        <form onSubmit={submit} noValidate className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_20rem]">
            <Card className="min-w-0">
                <CardHeader className="flex flex-row items-center justify-between gap-2">
                    <CardTitle>{t.edit}</CardTitle>
                    <Button type="button" variant="outline" size="sm" onClick={() => add()}>
                        <PlusIcon aria-hidden="true" />
                        {t.addTop}
                    </Button>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                    <RefusalAlert code={errors.cdr} />
                    {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                    {errors.folders ? <FieldError>{t.unfit}</FieldError> : null}
                    {rows.length === 0 ? <p className="text-muted-foreground text-sm">{t.empty}</p> : null}
                    <ul className="flex flex-col gap-2" aria-label={t.folders}>
                        {rows.map((row, index) => {
                            const id = `${prefix}-${row.id}`;
                            const invalid = errors[`folders.${index}.name`] !== undefined;
                            return (
                                <li
                                    key={row.id}
                                    style={{ paddingInlineStart: `${(row.depth - 1) * 1.5}rem` }}
                                    className={over === index ? 'border-primary border-t-2' : undefined}
                                    onDragOver={(event) => {
                                        if (dragged === null) return;
                                        event.preventDefault();
                                        setOver(index);
                                    }}
                                    onDrop={(event) => {
                                        event.preventDefault();
                                        drop(index);
                                    }}
                                >
                                    <div className="flex items-center gap-1">
                                        <DropdownMenu>
                                            <DropdownMenuTrigger
                                                render={
                                                    <Button
                                                        type="button"
                                                        variant="ghost"
                                                        size="icon-sm"
                                                        className="cursor-grab"
                                                        aria-label={`${t.move}: ${row.name}`}
                                                        draggable
                                                        onDragStart={(event) => {
                                                            event.dataTransfer.effectAllowed = 'move';
                                                            setDragged(index);
                                                        }}
                                                        onDragEnd={() => {
                                                            setDragged(null);
                                                            setOver(null);
                                                        }}
                                                    />
                                                }
                                            >
                                                <GripVerticalIcon aria-hidden="true" />
                                            </DropdownMenuTrigger>
                                            <DropdownMenuContent align="start" className="w-auto">
                                                {steps.map((step) => {
                                                    const moved = stepped(rows, index, step);
                                                    return (
                                                        <DropdownMenuItem
                                                            key={step}
                                                            disabled={moved === null}
                                                            onClick={() => moved && change(moved)}
                                                        >
                                                            {t.steps[step]}
                                                        </DropdownMenuItem>
                                                    );
                                                })}
                                            </DropdownMenuContent>
                                        </DropdownMenu>
                                        <Input
                                            id={id}
                                            aria-label={t.name}
                                            autoComplete="off"
                                            value={row.name}
                                            onChange={(event) =>
                                                change(
                                                    rows.map((other) =>
                                                        other.id === row.id
                                                            ? { ...other, name: event.target.value }
                                                            : other,
                                                    ),
                                                    `folders.${index}.name`,
                                                )
                                            }
                                            aria-invalid={invalid ? true : undefined}
                                            aria-describedby={invalid ? `${id}-error` : undefined}
                                        />
                                        <Button
                                            type="button"
                                            variant="ghost"
                                            size="icon-sm"
                                            aria-label={`${t.addSub}: ${row.name}`}
                                            onClick={() => add(index)}
                                        >
                                            <FolderPlusIcon aria-hidden="true" />
                                        </Button>
                                        <Button
                                            type="button"
                                            variant="ghost"
                                            size="icon-sm"
                                            aria-label={`${t.remove}: ${row.name}`}
                                            onClick={() => change(removed(rows, index))}
                                        >
                                            <Trash2Icon aria-hidden="true" />
                                        </Button>
                                    </div>
                                    {invalid ? <FieldError id={`${id}-error`}>{t.nameError}</FieldError> : null}
                                </li>
                            );
                        })}
                    </ul>
                    <p className="text-muted-foreground text-sm">{t.editLine}</p>
                </CardContent>
            </Card>
            <Card>
                <CardContent className="flex flex-col gap-4">
                    {directory.number === null ? null : (
                        <DefinitionList
                            items={[
                                {
                                    id: 'saves',
                                    label: t.savesAs,
                                    value: fill(t.versionValue, { number: directory.number + 1 }),
                                },
                                {
                                    id: 'replaces',
                                    label: t.replaces,
                                    value: fill(t.versionValue, { number: directory.number }),
                                },
                            ]}
                        />
                    )}
                    <StateField
                        states={states}
                        value={form.data.lifecycle}
                        error={errors.lifecycle}
                        onChange={(lifecycle) => form.setData('lifecycle', lifecycle)}
                    />
                    <Field data-invalid={reasonError ? true : undefined}>
                        <FieldLabel htmlFor="directory-reason">{t.reason}</FieldLabel>
                        <Textarea
                            id="directory-reason"
                            rows={3}
                            value={form.data.reason}
                            onChange={(event) => {
                                form.setData('reason', event.target.value);
                                form.clearErrors('reason');
                            }}
                            aria-invalid={reasonError ? true : undefined}
                        />
                        {reasonError ? <FieldError>{reasonError}</FieldError> : null}
                    </Field>
                    <div className="flex flex-wrap gap-2">
                        <Button type="submit" disabled={form.processing}>
                            {directory.number === null ? t.saveNew : fill(t.save, { number: directory.number + 1 })}
                        </Button>
                        <Link href={recordHref(ehrId, 'directory')} className={buttonVariants({ variant: 'outline' })}>
                            {t.cancel}
                        </Link>
                    </div>
                </CardContent>
            </Card>
        </form>
    );
}

/** The editor of a record's directory: its folders by name, order and depth, saved as one new version. */
export default function RecordDirectoryEdit({ ehrId, record, directory, states, now }: Readonly<Props>) {
    const t = useViewerMessages().directory;
    return (
        <>
            <Head title={t.edit} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="directory" now={now} />
                <Link
                    href={recordHref(ehrId, 'directory')}
                    className="text-muted-foreground inline-flex items-center gap-1 self-start text-sm"
                >
                    <ChevronLeftIcon className="size-4" aria-hidden="true" />
                    {t.back}
                </Link>
                {directory.state === 'failed' ? (
                    <FailureNote failure={directory.failure} />
                ) : directory.value === null ? (
                    <p className="text-muted-foreground text-sm">{t.none}</p>
                ) : (
                    <Editor
                        key={directory.value.version ?? ''}
                        ehrId={ehrId}
                        directory={directory.value}
                        states={states}
                    />
                )}
            </div>
        </>
    );
}

RecordDirectoryEdit.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'directory', href: recordHref(props.ehrId, 'directory') },
        { nav: 'editDirectory' },
    ],
});

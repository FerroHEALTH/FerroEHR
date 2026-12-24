// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    ConfirmDialog,
    DataTable,
    DataTableFacet,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    type DataTableColumn,
    type PageSize,
} from '@ferrohealth/ui';
import { Head, router, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { useRecorded } from '@/lib/use-recorded';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part, RecordHead } from '@/types/view';

/** An object a new tag may be set on (`views::tags::Choice`). */
type TagChoice = {
    on: 'composition' | 'ehrStatus';
    uid: string;
    name: string | null;
    start: string | null;
};

/** What an item tag is on (`views::tags::Kind`). */
type TagKind = 'composition' | 'ehrStatus' | 'directory' | 'unknown';

/** One item tag of a record (`views::tags::Row`). */
type TagRow = {
    key: string;
    value: string | null;
    path: string | null;
    on: TagKind;
    name: string | null;
    number: number | null;
    target: string;
};

/** The page's props (`handlers::tags::index`). */
type Props = {
    ehrId: string;
    record: Part<RecordHead>;
    tags: Part<TagRow[]>;
    choices: Part<TagChoice[]>;
    now: string;
};

/** The dialog that sets a tag: the object it is on, its key and its value. */
function SetTag({
    ehrId,
    choices,
    open,
    onOpenChange,
}: Readonly<{ ehrId: string; choices: TagChoice[]; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().tags;
    const { day } = useRecorded();
    const first = choices.find((choice) => choice.on === 'composition') ?? choices[0];
    const form = useForm({ on: first?.on ?? 'composition', uid: first?.uid ?? '', key: '', value: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const items = choices.map((choice) => ({
        value: choice.uid,
        label:
            choice.on === 'ehrStatus'
                ? t.kinds.ehrStatus
                : [choice.name ?? t.unnamed, choice.start ? day(choice.start) : null]
                      .filter((part): part is string => part !== null)
                      .join(' · '),
    }));
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post(recordHref(ehrId, 'tags'), {
            onSuccess: () => {
                form.reset('key', 'value');
                onOpenChange(false);
            },
        });
    };
    const error = (field: string) => (errors[field] ? (t.errors[errors[field]] ?? errors[field]) : undefined);
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <form onSubmit={submit} noValidate className="flex flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>{t.set}</DialogTitle>
                        <DialogDescription>{t.dialogLine}</DialogDescription>
                    </DialogHeader>
                    <FieldGroup>
                        <RefusalAlert code={errors.cdr} />
                        <Field data-invalid={error('on') ? true : undefined}>
                            <FieldLabel htmlFor="tag-on">{t.target}</FieldLabel>
                            <Select
                                items={items}
                                value={form.data.uid}
                                onValueChange={(uid) => {
                                    const choice = choices.find((candidate) => candidate.uid === uid);
                                    if (choice) form.setData({ ...form.data, on: choice.on, uid: choice.uid });
                                }}
                            >
                                <SelectTrigger id="tag-on" className="w-full">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {items.map((item) => (
                                        <SelectItem key={item.value} value={item.value}>
                                            {item.label}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                            {error('on') ? <FieldError>{error('on')}</FieldError> : null}
                        </Field>
                        <Field data-invalid={error('key') ? true : undefined}>
                            <FieldLabel htmlFor="tag-key">{t.key}</FieldLabel>
                            <Input
                                id="tag-key"
                                className="font-mono"
                                autoComplete="off"
                                aria-invalid={error('key') ? true : undefined}
                                value={form.data.key}
                                onChange={(event) => form.setData('key', event.target.value)}
                            />
                            <FieldDescription>{t.keyLine}</FieldDescription>
                            {error('key') ? <FieldError>{error('key')}</FieldError> : null}
                        </Field>
                        <Field data-invalid={error('value') ? true : undefined}>
                            <FieldLabel htmlFor="tag-value">{t.value}</FieldLabel>
                            <Input
                                id="tag-value"
                                className="font-mono"
                                autoComplete="off"
                                aria-invalid={error('value') ? true : undefined}
                                value={form.data.value}
                                onChange={(event) => form.setData('value', event.target.value)}
                            />
                            {error('value') ? <FieldError>{error('value')}</FieldError> : null}
                        </Field>
                    </FieldGroup>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                        <Button type="submit" disabled={form.processing}>
                            {t.submit}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

/**
 * A record's item tags: each tag's key and value with the object it is on, filtered by key or value
 * and by the tagged object in the browser, a dialog that sets a tag, and each row's removal.
 */
export default function RecordTags({ ehrId, record, tags, choices, now }: Readonly<Props>) {
    const t = useViewerMessages().tags;
    const [setting, setSetting] = useState(false);
    const [removing, setRemoving] = useState<TagRow | null>(null);
    const [processing, setProcessing] = useState(false);
    const [search, setSearch] = useState('');
    const [objects, setObjects] = useState<string[]>([]);
    const [page, setPage] = useState<{ index: number; size: PageSize }>({ index: 0, size: 25 });
    const all = tags.state === 'read' ? tags.value : [];
    const objectOf = (row: TagRow) => {
        const name = row.on === 'composition' ? (row.name ?? t.unnamed) : t.kinds[row.on];
        return row.number === null ? name : fill(t.version, { name, number: row.number });
    };
    const needle = search.trim().toLowerCase();
    const rows = all.filter(
        (row) =>
            (needle === '' ||
                row.key.toLowerCase().includes(needle) ||
                (row.value ?? '').toLowerCase().includes(needle)) &&
            (objects.length === 0 || objects.includes(objectOf(row))),
    );
    const labels = all.map(objectOf);
    const options = [...new Set(labels)].sort().map((value) => ({
        value,
        label: value,
        count: labels.filter((label) => label === value).length,
    }));
    const columns: DataTableColumn<TagRow>[] = [
        {
            id: 'key',
            header: t.key,
            cell: ({ row }) => <code className="font-mono text-xs font-medium">{row.original.key}</code>,
        },
        {
            id: 'value',
            header: t.value,
            meta: { phone: 'under' },
            cell: ({ row }) => <span className="font-mono text-xs">{row.original.value ?? ''}</span>,
        },
        { id: 'on', header: t.on, meta: { phone: 'under' }, cell: ({ row }) => t.kinds[row.original.on] },
        { id: 'object', header: t.object, meta: { phone: 'under' }, cell: ({ row }) => objectOf(row.original) },
        {
            id: 'path',
            header: t.path,
            meta: { phone: 'hide' },
            cell: ({ row }) => <code className="font-mono text-xs">{row.original.path ?? ''}</code>,
        },
    ];
    const remove = () => {
        if (!removing || (removing.on !== 'composition' && removing.on !== 'ehrStatus')) return;
        router.delete(recordHref(ehrId, 'tags'), {
            data: { on: removing.on, target: removing.target, key: removing.key },
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                setRemoving(null);
            },
        });
    };
    const resetPage = () => setPage({ index: 0, size: page.size });
    const settable = choices.state === 'read' && choices.value.length > 0 ? choices.value : null;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="tags"
                    now={now}
                    primary={
                        settable ? (
                            <Button type="button" onClick={() => setSetting(true)}>
                                {t.set}
                            </Button>
                        ) : undefined
                    }
                />
                <p className="text-muted-foreground text-sm">{t.line}</p>
                {tags.state === 'failed' ? (
                    <FailureNote failure={tags.failure} />
                ) : (
                    <DataTable
                        caption={t.caption}
                        columns={columns}
                        rows={rows.slice(page.index * page.size, (page.index + 1) * page.size)}
                        rowId={(row) => `${row.target} ${row.key} ${row.path ?? ''}`}
                        page={{ ...page, total: rows.length }}
                        sorting={[]}
                        onPageChange={setPage}
                        onSortingChange={() => undefined}
                        search={{
                            kind: 'live',
                            value: search,
                            onChange: (value) => {
                                setSearch(value);
                                resetPage();
                            },
                            placeholder: t.filter,
                        }}
                        filters={
                            <DataTableFacet
                                title={t.tagged}
                                options={options}
                                selected={objects}
                                onChange={(selected) => {
                                    setObjects(selected);
                                    resetPage();
                                }}
                                clearLabel={t.clear}
                            />
                        }
                        optionalColumns={['path']}
                        rowActions={(row) =>
                            row.on === 'composition' || row.on === 'ehrStatus'
                                ? [
                                      {
                                          id: 'remove',
                                          label: t.remove,
                                          destructive: true,
                                          onSelect: () => setRemoving(row),
                                      },
                                  ]
                                : []
                        }
                        empty={<p className="text-muted-foreground text-sm">{all.length === 0 ? t.none : t.noMatch}</p>}
                    />
                )}
            </div>
            {settable ? <SetTag ehrId={ehrId} choices={settable} open={setting} onOpenChange={setSetting} /> : null}
            <ConfirmDialog
                open={removing !== null}
                onOpenChange={(open) => {
                    if (!open) setRemoving(null);
                }}
                title={fill(t.removeTitle, { key: removing?.key ?? '' })}
                description={fill(t.removeLine, { object: removing ? objectOf(removing) : '' })}
                confirmLabel={t.removeConfirm}
                onConfirm={remove}
                destructive
                processing={processing}
            />
        </>
    );
}

RecordTags.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'tags' },
    ],
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Badge,
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Textarea,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, router, useForm } from '@inertiajs/react';
import { ChevronDownIcon, PlusIcon, XIcon } from 'lucide-react';
import { useMemo, useRef, useState, type FormEvent, type ReactNode } from 'react';

import { BarredTemplates } from '@/components/BarredTemplates';
import { CodeSelect } from '@/components/CodeSelect';
import { EventFields } from '@/components/EventFields';
import { FailureNote } from '@/components/FailureNote';
import { LifecycleSelect } from '@/components/LifecycleSelect';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { StateField } from '@/components/StateField';
import { StatusFields } from '@/components/StatusFields';
import { TemplateFields } from '@/components/TemplateFields';
import { useViewerMessages } from '@/lang';
import {
    changeCode,
    changeErrors,
    isRefused,
    decimalMark,
    flatLines,
    postedChange,
    replacedVersion,
    type StagedChange,
} from '@/lib/contribution';
import { useRecorded } from '@/lib/use-recorded';
import { useReach } from '@/lib/reach';
import { recordHref } from '@/lib/ehr';
import { counted, fill } from '@/lib/format';
import { localMinute } from '@/lib/minute';
import { startingSetting, startingValues } from '@/lib/form';
import { INCOMPLETE, keptState, keptStateOf } from '@/lib/lifecycle';
import type { FrameProps } from '@/types/global';
import type {
    CompositionRow,
    EditedVersion,
    EhrStatusView,
    Failure,
    LifecycleStates,
    OpenedForm,
    Part,
    PatientRow,
    TemplateForm,
} from '@/types/view';

/** The form of one change as the server draws it (`handlers::contribute::Draft`). */
type Draft =
    | { kind: 'creation'; form: Part<TemplateForm> }
    | { kind: 'version'; version: Part<EditedVersion>; form: Part<OpenedForm | null> | null }
    | { kind: 'status'; status: Part<EhrStatusView>; states: Part<LifecycleStates> | null };

/** The page's props (`handlers::contribute::new`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    templates: Part<string[]>;
    compositions: Part<CompositionRow[]>;
    draft: Draft | null;
    changeTypes: string[];
    contributionTypes: string[];
    now: string;
};

/** What the panel beside the list shows. */
type Panel =
    | { kind: 'pick'; of: 'creation' | 'version' }
    | { kind: 'edit'; change: StagedChange }
    | { kind: 'show'; id: string }
    | { kind: 'failed'; failure: Failure }
    /** A version no form edits, and why. */
    | { kind: 'closed'; why: 'template' | 'unopened' };

/** The panel a draft opens: its form, or why the CDR gave none. */
function opened(id: string, draft: Draft, props: Props): Panel {
    if (draft.kind === 'creation') {
        if (draft.form.state === 'failed') return { kind: 'failed', failure: draft.form.failure };
        const form = draft.form.value;
        const event = { start: localMinute(props.now), setting: startingSetting(form) };
        return { kind: 'edit', change: { id, kind: 'creation', form, event, values: startingValues(form) } };
    }
    if (draft.kind === 'version') {
        if (draft.version.state === 'failed') return { kind: 'failed', failure: draft.version.failure };
        if (draft.form === null) return { kind: 'closed', why: 'template' };
        if (draft.form.state === 'failed') return { kind: 'failed', failure: draft.form.failure };
        if (draft.form.value === null) return { kind: 'closed', why: 'unopened' };
        const { form, filled } = draft.form.value;
        return {
            kind: 'edit',
            change: {
                id,
                kind: 'version',
                form,
                version: draft.version.value,
                changeType: props.changeTypes[0] ?? '',
                lifecycle: keptState(draft.version.value),
                values: startingValues(form, filled),
            },
        };
    }
    if (draft.status.state === 'failed') return { kind: 'failed', failure: draft.status.failure };
    const current = draft.status.value;
    return {
        kind: 'edit',
        change: {
            id,
            kind: 'status',
            current,
            states: draft.states,
            lifecycle: keptStateOf(draft.states),
            status: {
                queryable: current.queryable,
                modifiable: current.modifiable,
                namespace: current.namespace ?? '',
                subject: '',
            },
        },
    };
}

/** The name a staged change goes by, with the version it makes. */
function useChangeName(): (change: StagedChange) => string {
    const t = useViewerMessages().newContribution;
    return (change) => {
        if (change.kind === 'creation') return t.creation;
        const { name, number } =
            change.kind === 'version'
                ? { name: change.version.name ?? change.form.template, number: change.version.number }
                : { name: t.status, number: change.current.number };
        return number === null
            ? fill(t.stepUnnumbered, { name })
            : fill(t.step, { name, from: number, to: number + 1 });
    };
}

/** What a status change writes, in words; a new subject id is named and never shown. */
function useStatusLines(): (change: StagedChange & { kind: 'status' }) => string[] {
    const { newContribution: t, ehrStatus } = useViewerMessages();
    return ({ status }) => [
        `${ehrStatus.queryable}: ${status.queryable ? ehrStatus.yes : ehrStatus.no}`,
        `${ehrStatus.modifiable}: ${status.modifiable ? ehrStatus.yes : ehrStatus.no}`,
        ...(status.namespace.trim() === '' ? [] : [`${ehrStatus.namespace}: ${status.namespace.trim()}`]),
        ...(status.subject.trim() === '' ? [] : [t.subjectNew]),
    ];
}

/** The picker of the template or the composition a change is staged of. */
function Picker({
    label,
    placeholder,
    description,
    items,
    onPick,
}: Readonly<{
    label: string;
    placeholder: string;
    description: string;
    items: { value: string; label: string }[];
    onPick: (value: string) => void;
}>) {
    return (
        <Field>
            <FieldLabel htmlFor="pick">{label}</FieldLabel>
            <Select items={items} value={null} onValueChange={(next: string | null) => next !== null && onPick(next)}>
                <SelectTrigger id="pick" className="w-full">
                    <SelectValue placeholder={placeholder} />
                </SelectTrigger>
                <SelectContent>
                    {items.map((item) => (
                        <SelectItem key={item.value} value={item.value}>
                            {item.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            <FieldDescription>{description}</FieldDescription>
        </Field>
    );
}

/** The form of one change, kept here until it is staged. */
function Editor({
    initial,
    isStaged,
    errors,
    changeTypes,
    title,
    onStage,
    onCancel,
}: Readonly<{
    initial: StagedChange;
    isStaged: boolean;
    errors: Partial<Record<string, string>>;
    changeTypes: string[];
    title: string;
    onStage: (change: StagedChange) => void;
    onCancel: () => void;
}>) {
    const { newContribution: t, compositionEdit } = useViewerMessages();
    const [change, setChange] = useState(initial);
    const formError = ['territory', 'composer', 'template', 'values', 'version']
        .map((key) => {
            const code = errors[key];
            // A code of the values says what is wrong with them, in the words of the edit page.
            return code ? ((key === 'values' ? compositionEdit.errors[code] : undefined) ?? t.errors[key]) : undefined;
        })
        .find((message) => message !== undefined);
    const submit = (event: FormEvent) => {
        event.preventDefault();
        onStage(change);
    };
    return (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
            <h2 className="font-semibold">{title}</h2>
            {formError ? <FieldError>{formError}</FieldError> : null}
            {change.kind === 'creation' ? (
                <EventFields
                    event={change.event}
                    settings={change.form.settings}
                    errors={errors}
                    onChange={(event) => setChange({ ...change, event: { ...change.event, ...event } })}
                />
            ) : null}
            {change.kind === 'version' ? (
                <>
                    <CodeSelect
                        id="change-type"
                        label={compositionEdit.changeType}
                        description={compositionEdit.changeTypeLine}
                        codes={changeTypes}
                        words={compositionEdit.changeTypes}
                        value={change.changeType}
                        error={errors.changeType ? compositionEdit.errors.changeType : undefined}
                        onChange={(changeType) => setChange({ ...change, changeType })}
                    />
                    <LifecycleSelect
                        version={change.version}
                        value={change.lifecycle}
                        error={errors.lifecycle}
                        onChange={(lifecycle) => setChange({ ...change, lifecycle })}
                    />
                </>
            ) : null}
            {change.kind === 'status' ? (
                <>
                    <StatusFields
                        value={change.status}
                        hasSubject={change.current.hasSubject}
                        error={errors.subject}
                        onChange={(status) => setChange({ ...change, status: { ...change.status, ...status } })}
                    />
                    <StateField
                        states={change.states}
                        value={change.lifecycle}
                        error={errors.lifecycle}
                        onChange={(lifecycle) => setChange({ ...change, lifecycle })}
                    />
                </>
            ) : (
                <TemplateFields
                    form={change.form}
                    values={change.values}
                    errors={errors}
                    draft={change.kind === 'version' && change.lifecycle === INCOMPLETE}
                    onChange={(key, value) => setChange({ ...change, values: { ...change.values, [key]: value } })}
                />
            )}
            <div className="flex flex-wrap gap-2">
                <Button type="submit">{isStaged ? t.update : t.add}</Button>
                <Button type="button" variant="outline" onClick={onCancel}>
                    {t.cancel}
                </Button>
            </div>
        </form>
    );
}

/** What a staged change writes: a composition's FLAT keys, or the status in words. */
function Shown({ change, title }: Readonly<{ change: StagedChange; title: string }>) {
    const { newContribution: t, compositionEdit } = useViewerMessages();
    const locale = useLocale();
    const statusLines = useStatusLines();
    const from =
        change.kind === 'version' ? change.version.number : change.kind === 'status' ? change.current.number : null;
    const lines = change.kind === 'status' ? [] : flatLines(change.form, change.values, decimalMark(locale));
    return (
        <div className="flex flex-col gap-3">
            <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h2 className="font-semibold">{title}</h2>
                {change.kind === 'status' ? null : <span className="text-muted-foreground text-sm">{t.flat}</span>}
            </div>
            {change.kind === 'status' ? (
                <ul className="flex flex-col gap-1 text-sm">
                    {statusLines(change).map((line) => (
                        <li key={line}>{line}</li>
                    ))}
                </ul>
            ) : lines.length === 0 ? (
                <p className="text-muted-foreground text-sm">{t.nothing}</p>
            ) : (
                <pre className="bg-muted rounded-md p-3 font-mono text-xs break-words whitespace-pre-wrap">
                    {lines.map(({ key, json }) => `${key}: ${json}`).join('\n')}
                </pre>
            )}
            {change.kind === 'version' ? (
                <p className="text-muted-foreground text-sm">
                    {`${compositionEdit.lifecycle}: ${compositionEdit.lifecycles[change.lifecycle] ?? compositionEdit.lifecycleNone}`}
                </p>
            ) : null}
            {change.kind === 'creation' ? null : (
                <p className="text-muted-foreground text-sm">
                    {from === null ? t.replacesUnnumbered : fill(t.replaces, { from })}
                </p>
            )}
        </div>
    );
}

/** That a change is refused: where, when the CDR refused it and its form has no field for that. */
function ChangeError({ errors }: Readonly<{ errors: Partial<Record<string, string>> }>) {
    const t = useViewerMessages().newContribution;
    const { refused } = errors;
    if (refused !== undefined)
        return <FieldError>{refused === 'unplaced' ? t.refused : fill(t.refusedAt, { where: refused })}</FieldError>;
    return Object.keys(errors).length > 0 ? <FieldError>{t.check}</FieldError> : null;
}

/** The staged changes, each with its kind, its name, Edit and Remove. */
function StagedList({
    staged,
    errors,
    shown,
    onShow,
    onEdit,
    onRemove,
}: Readonly<{
    staged: StagedChange[];
    errors: Partial<Record<string, string>>;
    /** The id of the change the panel shows. */
    shown: string | null;
    onShow: (change: StagedChange) => void;
    onEdit: (change: StagedChange) => void;
    onRemove: (change: StagedChange) => void;
}>) {
    const t = useViewerMessages().newContribution;
    const nameOf = useChangeName();
    const statusLines = useStatusLines();
    if (staged.length === 0) return <p className="text-muted-foreground text-sm">{t.none}</p>;
    return (
        <ul className="flex flex-col divide-y">
            {staged.map((change, index) => {
                const name = nameOf(change);
                const detail = change.kind === 'status' ? statusLines(change).join(', ') : change.form.template;
                return (
                    <li key={change.id} className="flex flex-wrap items-center gap-x-3 gap-y-2 py-3">
                        <Badge variant="outline">{t.changeTypes[changeCode(change)]}</Badge>
                        <div className="flex min-w-0 flex-1 basis-48 flex-col">
                            <button
                                type="button"
                                aria-label={fill(t.open, { name })}
                                aria-current={shown === change.id ? 'true' : undefined}
                                className="self-start text-left text-sm font-medium underline-offset-4 hover:underline"
                                onClick={() => onShow(change)}
                            >
                                {name}
                            </button>
                            <span
                                className={`text-muted-foreground text-xs break-words ${change.kind === 'status' ? '' : 'font-mono'}`}
                            >
                                {detail}
                            </span>
                            <ChangeError errors={changeErrors(errors, index)} />
                        </div>
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            aria-label={fill(t.edit, { name })}
                            onClick={() => onEdit(change)}
                        >
                            {t.editShort}
                        </Button>
                        <Button
                            type="button"
                            variant="ghost"
                            size="icon-sm"
                            aria-label={fill(t.remove, { name })}
                            onClick={() => onRemove(change)}
                        >
                            <XIcon aria-hidden="true" />
                        </Button>
                    </li>
                );
            })}
        </ul>
    );
}

/**
 * Several changes of a record as one contribution. The browser holds each staged change until the
 * commit posts them together; a refusal, a version replaced meanwhile among them, keeps every one.
 */
export default function NewContribution(props: Readonly<Props>) {
    const { ehrId, record, templates, compositions, changeTypes, contributionTypes, now } = props;
    const { newContribution: t, newComposition, compositionEdit } = useViewerMessages();
    const locale = useLocale();
    const { number } = useFormat();
    const { written } = useRecorded();
    const nameOf = useChangeName();
    const { barredTemplates } = useReach();
    const next = useRef(0);
    const [staged, setStaged] = useState<StagedChange[]>([]);
    const [panel, setPanel] = useState<Panel | null>(null);
    const form = useForm({ description: '', changeType: contributionTypes[0] ?? '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const replaced = new Set(staged.map(replacedVersion));

    // A change of the list moves the indexes the errors name, so they go with it.
    const restage = (changes: StagedChange[]) => {
        setStaged(changes);
        form.clearErrors();
    };
    const open = (data: { template: string } | { version: string } | { status: true }) =>
        router.reload({
            only: ['draft'],
            data,
            preserveUrl: true,
            onSuccess: (page) => {
                const { draft } = page.props as unknown as Props;
                next.current += 1;
                if (draft) setPanel(opened(`change-${next.current}`, draft, props));
            },
        });
    const stage = (change: StagedChange) => {
        const at = staged.findIndex((other) => other.id === change.id);
        if (at < 0) restage([...staged, change]);
        else {
            setStaged(staged.with(at, change));
            // The other changes keep their place, and so do their refusals.
            const others = Object.entries(errors).filter(
                ([key]) => key.startsWith('changes.') && !key.startsWith(`changes.${at}.`),
            );
            form.clearErrors();
            form.setError(Object.fromEntries(others) as Record<'description', string>);
        }
        setPanel({ kind: 'show', id: change.id });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, changes: staged.map(postedChange) }));
        form.post(recordHref(ehrId, 'contributions'), {
            preserveScroll: true,
            // The form of the first refused change opens, which lists each value and leads to it.
            onError: (refused) => {
                const change = staged.find((_, index) => Object.keys(changeErrors(refused, index)).length > 0);
                if (change) setPanel({ kind: 'edit', change });
            },
        });
    };

    const shown = panel?.kind === 'show' ? staged.find((change) => change.id === panel.id) : undefined;
    const editing = panel?.kind === 'edit' ? panel.change : undefined;
    const editingIndex = editing ? staged.findIndex((change) => change.id === editing.id) : -1;
    const editingErrors = useMemo(
        () => (editingIndex >= 0 ? changeErrors(errors, editingIndex) : {}),
        [errors, editingIndex],
    );
    const formError = errors.changes ? t.errors.count : errors.committer ? t.errors.committer : undefined;

    let beside: ReactNode = null;
    if (panel?.kind === 'pick' && panel.of === 'creation')
        beside =
            templates.state === 'failed' ? (
                <FailureNote failure={templates.failure} />
            ) : (
                <div className="flex flex-col gap-2">
                    <Picker
                        label={newComposition.template}
                        placeholder={newComposition.pickTemplate}
                        description={newComposition.templateLine}
                        items={templates.value
                            .filter((id) => !barredTemplates.includes(id))
                            .map((id) => ({ value: id, label: id }))}
                        onPick={(template) => open({ template })}
                    />
                    <BarredTemplates of={templates.value} />
                </div>
            );
    else if (panel?.kind === 'pick')
        beside =
            compositions.state === 'failed' ? (
                <FailureNote failure={compositions.failure} />
            ) : (
                <Picker
                    label={t.composition}
                    placeholder={t.pickComposition}
                    description={t.newest}
                    items={compositions.value.flatMap((row) =>
                        row.uid === null || replaced.has(row.uid)
                            ? []
                            : [
                                  {
                                      value: row.uid,
                                      label: [row.name ?? row.template, row.start ? written(row.start) : null]
                                          .filter((part) => part !== null)
                                          .join(', '),
                                  },
                              ],
                    )}
                    onPick={(version) => open({ version })}
                />
            );
    else if (panel?.kind === 'failed') beside = <FailureNote failure={panel.failure} />;
    else if (panel?.kind === 'closed')
        beside = (
            <p className="text-muted-foreground text-sm">
                {panel.why === 'template' ? t.noTemplate : compositionEdit.notOpened}
            </p>
        );
    else if (editing)
        beside = (
            <Editor
                key={editing.id}
                initial={editing}
                isStaged={editingIndex >= 0}
                errors={editingErrors}
                changeTypes={changeTypes}
                title={nameOf(editing)}
                onStage={stage}
                onCancel={() => setPanel(editingIndex >= 0 ? { kind: 'show', id: editing.id } : null)}
            />
        );
    else if (shown) beside = <Shown change={shown} title={nameOf(shown)} />;

    const descriptionError = errors.description ? t.errors[errors.description] : undefined;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="contributions" now={now} />
                <div className="flex flex-col gap-1">
                    <Link
                        href={recordHref(ehrId, 'contributions')}
                        className="text-muted-foreground self-start text-sm hover:underline"
                    >
                        ‹ {t.back}
                    </Link>
                    <h2 className="text-xl font-semibold">{t.title}</h2>
                    <p className="text-muted-foreground text-sm">{t.line}</p>
                </div>
                <div className="flex flex-wrap items-start gap-6">
                    <Card className="min-w-0 flex-[3_1_30rem]">
                        <CardHeader className="flex flex-row items-center justify-between gap-2">
                            <CardTitle level={3}>{t.staged}</CardTitle>
                            <DropdownMenu>
                                <DropdownMenuTrigger render={<Button type="button" variant="outline" size="sm" />}>
                                    <PlusIcon aria-hidden="true" />
                                    {t.stage}
                                    <ChevronDownIcon aria-hidden="true" />
                                </DropdownMenuTrigger>
                                <DropdownMenuContent align="end" className="w-auto">
                                    <DropdownMenuItem onClick={() => setPanel({ kind: 'pick', of: 'creation' })}>
                                        {t.creation}
                                    </DropdownMenuItem>
                                    <DropdownMenuItem onClick={() => setPanel({ kind: 'pick', of: 'version' })}>
                                        {t.version}
                                    </DropdownMenuItem>
                                    <DropdownMenuItem
                                        disabled={staged.some((change) => change.kind === 'status')}
                                        onClick={() => open({ status: true })}
                                    >
                                        {t.status}
                                    </DropdownMenuItem>
                                </DropdownMenuContent>
                            </DropdownMenu>
                        </CardHeader>
                        <CardContent>
                            <form onSubmit={submit} noValidate className="flex flex-col gap-4">
                                <RefusalAlert code={errors.cdr} explain={t.refusals} />
                                {staged.some((_, index) => isRefused(changeErrors(errors, index))) ? (
                                    <FieldError>{t.oneRefused}</FieldError>
                                ) : null}
                                {errors.version ? (
                                    <Alert variant="destructive">
                                        <AlertDescription>{t.stale}</AlertDescription>
                                    </Alert>
                                ) : null}
                                <StagedList
                                    staged={staged}
                                    errors={errors}
                                    shown={shown?.id ?? null}
                                    onShow={(change) => setPanel({ kind: 'show', id: change.id })}
                                    onEdit={(change) => setPanel({ kind: 'edit', change })}
                                    onRemove={(change) => {
                                        restage(staged.filter((other) => other.id !== change.id));
                                        if (shown?.id === change.id || editing?.id === change.id) setPanel(null);
                                    }}
                                />
                                <Field data-invalid={descriptionError ? true : undefined}>
                                    <FieldLabel htmlFor="description">{t.description}</FieldLabel>
                                    <Textarea
                                        id="description"
                                        rows={3}
                                        maxLength={500}
                                        aria-invalid={descriptionError ? true : undefined}
                                        value={form.data.description}
                                        onChange={(event) => {
                                            form.setData('description', event.target.value);
                                            form.clearErrors('description');
                                        }}
                                    />
                                    {descriptionError ? <FieldError>{descriptionError}</FieldError> : null}
                                </Field>
                                <CodeSelect
                                    id="contribution-type"
                                    label={t.changeType}
                                    codes={contributionTypes}
                                    words={t.changeTypes}
                                    value={form.data.changeType}
                                    error={errors.changeType ? t.errors.changeType : undefined}
                                    onChange={(code) => {
                                        form.setData('changeType', code);
                                        form.clearErrors('changeType');
                                    }}
                                />
                                {formError ? <FieldError>{formError}</FieldError> : null}
                                {editing && staged.length > 0 ? (
                                    <p className="text-muted-foreground text-sm">{t.unstaged}</p>
                                ) : null}
                                <div className="flex flex-wrap gap-2">
                                    <Button
                                        type="submit"
                                        disabled={form.processing || staged.length === 0 || editing !== undefined}
                                    >
                                        {counted(locale, staged.length, t.commit, number(staged.length))}
                                    </Button>
                                    <Link
                                        href={recordHref(ehrId, 'contributions')}
                                        className={buttonVariants({ variant: 'outline' })}
                                    >
                                        {t.cancel}
                                    </Link>
                                </div>
                            </form>
                        </CardContent>
                    </Card>
                    {beside ? (
                        <Card className="min-w-0 flex-[2_1_22rem]">
                            <CardContent>{beside}</CardContent>
                        </Card>
                    ) : null}
                </div>
            </div>
        </>
    );
}

NewContribution.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'contributions', href: recordHref(props.ehrId, 'contributions') },
        { nav: 'newContribution' },
    ],
});

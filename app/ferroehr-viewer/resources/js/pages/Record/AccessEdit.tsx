// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    buttonVariants,
    Card,
    CardContent,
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
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Switch,
    SwitchField,
    Table,
    TableBody,
    TableCaption,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    Textarea,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { Trash2 } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { useDirectiveWords } from '@/lib/access';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { AccessDirective, AccessSettings, Part, PatientRow } from '@/types/view';

/** The page's props (`handlers::access::edit`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    settings: Part<AccessSettings>;
    now: string;
};

/** One row of the form (`handlers::access::DirectiveInput`): a kept directive by its place, or a new one. */
type Row = {
    kept?: number;
    name: string;
    kind?: string;
    effect?: string;
    from?: string;
    until?: string;
    emergency: boolean;
};

/** The kinds a directive of an EHR takes (draft access control, `ACCESS_DIRECTIVE.kind`). */
const KINDS = ['consent', 'restriction', 'opt_out', 'delegation'];

/** Whether a directive of `kind` must deny (`Restriction_denies`, `Opt_out_denies_whole_record`). */
const denies = (kind: string) => kind === 'restriction' || kind === 'opt_out';

/** The dialog that adds a directive covering the whole record: its name, kind, effect, period and emergency override. */
function AddDirective({
    open,
    onOpenChange,
    onAdd,
}: Readonly<{ open: boolean; onOpenChange: (open: boolean) => void; onAdd: (row: Row) => void }>) {
    const t = useViewerMessages().access;
    const words = useDirectiveWords();
    const blank: Row = { name: '', kind: 'consent', effect: 'permit', from: '', until: '', emergency: false };
    const [row, setRow] = useState<Row>(blank);
    const kind = row.kind ?? 'consent';
    const backwards = row.from && row.until ? row.until < row.from : false;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (row.name.trim() === '' || backwards) return;
        onAdd({ ...row, from: row.from || undefined, until: row.until || undefined });
        setRow(blank);
        onOpenChange(false);
    };
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent>
                <form onSubmit={submit} noValidate className="flex flex-col gap-4">
                    <DialogHeader>
                        <DialogTitle>{t.addTitle}</DialogTitle>
                        <DialogDescription>{t.addLine}</DialogDescription>
                    </DialogHeader>
                    <FieldGroup>
                        <Field>
                            <FieldLabel htmlFor="directive-name">{t.name}</FieldLabel>
                            <Input
                                id="directive-name"
                                autoComplete="off"
                                value={row.name}
                                onChange={(event) => setRow({ ...row, name: event.target.value })}
                            />
                        </Field>
                        <div className="grid gap-4 sm:grid-cols-2">
                            <Field>
                                <FieldLabel htmlFor="directive-kind">{t.kind}</FieldLabel>
                                <Select
                                    items={KINDS.map((value) => ({ value, label: words.kind(value) }))}
                                    value={kind}
                                    onValueChange={(next) =>
                                        typeof next === 'string' &&
                                        setRow({ ...row, kind: next, effect: denies(next) ? 'deny' : row.effect })
                                    }
                                >
                                    <SelectTrigger id="directive-kind" className="w-full">
                                        <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {KINDS.map((value) => (
                                            <SelectItem key={value} value={value}>
                                                {words.kind(value)}
                                            </SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                            </Field>
                            <Field>
                                <FieldLabel htmlFor="directive-effect">{t.effect}</FieldLabel>
                                <Select
                                    items={['permit', 'deny'].map((value) => ({ value, label: words.effect(value) }))}
                                    value={row.effect ?? 'permit'}
                                    disabled={denies(kind)}
                                    onValueChange={(next) =>
                                        typeof next === 'string' && setRow({ ...row, effect: next })
                                    }
                                >
                                    <SelectTrigger id="directive-effect" className="w-full">
                                        <SelectValue />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {['permit', 'deny'].map((value) => (
                                            <SelectItem key={value} value={value}>
                                                {words.effect(value)}
                                            </SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                            </Field>
                            <Field>
                                <FieldLabel htmlFor="directive-from">{t.fromDay}</FieldLabel>
                                <Input
                                    id="directive-from"
                                    type="date"
                                    value={row.from}
                                    onChange={(event) => setRow({ ...row, from: event.target.value })}
                                />
                            </Field>
                            <Field data-invalid={backwards ? true : undefined}>
                                <FieldLabel htmlFor="directive-until">{t.untilDay}</FieldLabel>
                                <Input
                                    id="directive-until"
                                    type="date"
                                    aria-invalid={backwards ? true : undefined}
                                    value={row.until}
                                    onChange={(event) => setRow({ ...row, until: event.target.value })}
                                />
                                {backwards ? <FieldError>{t.directiveErrors.period}</FieldError> : null}
                            </Field>
                        </div>
                        {row.effect === 'deny' ? (
                            <SwitchField
                                name="directive-emergency"
                                label={t.emergencyOverrides}
                                checked={row.emergency}
                                onChange={(checked) => setRow({ ...row, emergency: checked })}
                            />
                        ) : null}
                    </FieldGroup>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                        <Button type="submit" disabled={row.name.trim() === '' || backwards}>
                            {t.add}
                        </Button>
                    </DialogFooter>
                </form>
            </DialogContent>
        </Dialog>
    );
}

/** The form over settings the viewer reads: the directives to keep, rename, remove or add, and the note. */
function EditForm({
    ehrId,
    version,
    number,
    stored,
}: Readonly<{ ehrId: string; version: string; number: number | null; stored: AccessDirective[] }>) {
    const t = useViewerMessages().access;
    const words = useDirectiveWords();
    const [adding, setAdding] = useState(false);
    const form = useForm<{ version: string; directives: Row[]; reason: string }>({
        version,
        directives: stored.map((directive, kept) => ({ kept, name: directive.name, emergency: directive.emergency })),
        reason: '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const rows = form.data.directives;
    const change = (at: number, row: Row) =>
        form.setData(
            'directives',
            rows.map((current, index) => (index === at ? row : current)),
        );
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(recordHref(ehrId, 'access'));
    };
    const rowError = Object.keys(errors).some((key) => key.startsWith('directives.'))
        ? t.directiveErrors.name
        : undefined;
    const directiveError = errors.directives ? t.directiveErrors[errors.directives] : rowError;
    const reasonError = errors.reason ? t.reasonErrors[errors.reason] : undefined;
    const shown = (row: Row): Pick<AccessDirective, 'kind' | 'effect' | 'from' | 'until'> & Partial<AccessDirective> =>
        row.kept === undefined
            ? {
                  kind: row.kind ?? '',
                  effect: row.effect ?? '',
                  from: row.from ?? null,
                  until: row.until ?? null,
              }
            : (stored[row.kept] ?? { kind: '', effect: '', from: null, until: null });
    return (
        <>
            <form onSubmit={submit} noValidate className="flex flex-col gap-6">
                <RefusalAlert code={errors.cdr} />
                {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                {errors.scheme ? <FieldError>{t.schemeError}</FieldError> : null}
                {errors.lifecycle ? <FieldError>{t.lifecycleError}</FieldError> : null}
                <Card>
                    <CardContent className="flex flex-col gap-4">
                        <Table>
                            <TableCaption className="sr-only">{t.caption}</TableCaption>
                            <TableHeader>
                                <TableRow>
                                    <TableHead>{t.directive}</TableHead>
                                    <TableHead phone="under">{t.kind}</TableHead>
                                    <TableHead phone="under">{t.effect}</TableHead>
                                    <TableHead phone="under">{t.covers}</TableHead>
                                    <TableHead phone="under">{t.names}</TableHead>
                                    <TableHead phone="under">{t.period}</TableHead>
                                    <TableHead phone="under">{t.emergency}</TableHead>
                                    <TableHead>
                                        <span className="sr-only">{t.remove}</span>
                                    </TableHead>
                                </TableRow>
                            </TableHeader>
                            <TableBody>
                                {rows.map((row, index) => {
                                    const directive = shown(row);
                                    const label = fill(t.nameOf, { number: index + 1 });
                                    const effect = (
                                        <Badge variant={directive.effect === 'deny' ? 'destructive' : 'secondary'}>
                                            {words.effect(directive.effect)}
                                        </Badge>
                                    );
                                    const covers = directive.covers
                                        ? words.covers(directive as AccessDirective)
                                        : t.wholeRecord;
                                    const names = directive.names
                                        ? words.names(directive as AccessDirective)
                                        : t.everyone;
                                    const emergency =
                                        directive.effect === 'deny' ? (
                                            <Switch
                                                aria-label={fill(t.emergencyOf, { number: index + 1 })}
                                                checked={row.emergency}
                                                onCheckedChange={(checked) =>
                                                    change(index, { ...row, emergency: checked })
                                                }
                                            />
                                        ) : (
                                            <span className="text-muted-foreground">{t.notApplicable}</span>
                                        );
                                    return (
                                        <TableRow key={row.kept === undefined ? `new-${index}` : `kept-${row.kept}`}>
                                            <TableCell
                                                className="min-w-48"
                                                under={[
                                                    { label: t.kind, value: words.kind(directive.kind) },
                                                    { label: t.effect, value: effect },
                                                    { label: t.covers, value: covers },
                                                    { label: t.names, value: names },
                                                    { label: t.period, value: words.period(directive) },
                                                    {
                                                        label: t.emergency,
                                                        value: (
                                                            <span className="inline-flex items-center gap-2">
                                                                <span aria-hidden>{t.emergency}</span>
                                                                {emergency}
                                                            </span>
                                                        ),
                                                    },
                                                ]}
                                            >
                                                <Input
                                                    aria-label={label}
                                                    autoComplete="off"
                                                    value={row.name}
                                                    onChange={(event) =>
                                                        change(index, { ...row, name: event.target.value })
                                                    }
                                                />
                                            </TableCell>
                                            <TableCell phone="under" oneLine>
                                                {words.kind(directive.kind)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine>
                                                {effect}
                                            </TableCell>
                                            <TableCell phone="under">{covers}</TableCell>
                                            <TableCell phone="under">{names}</TableCell>
                                            <TableCell phone="under">{words.period(directive)}</TableCell>
                                            <TableCell phone="under" oneLine>
                                                {emergency}
                                            </TableCell>
                                            <TableCell oneLine>
                                                <Button
                                                    type="button"
                                                    variant="ghost"
                                                    size="icon"
                                                    aria-label={fill(t.removeOf, { number: index + 1 })}
                                                    onClick={() =>
                                                        form.setData(
                                                            'directives',
                                                            rows.filter((_, at) => at !== index),
                                                        )
                                                    }
                                                >
                                                    <Trash2 aria-hidden />
                                                </Button>
                                            </TableCell>
                                        </TableRow>
                                    );
                                })}
                            </TableBody>
                        </Table>
                        {rows.length === 0 ? <p className="text-muted-foreground text-sm">{t.none}</p> : null}
                        {directiveError ? <FieldError>{directiveError}</FieldError> : null}
                        <div>
                            <Button type="button" variant="outline" onClick={() => setAdding(true)}>
                                {t.addDirective}
                            </Button>
                        </div>
                    </CardContent>
                </Card>
                <Field data-invalid={reasonError ? true : undefined} className="max-w-2xl">
                    <FieldLabel htmlFor="reason">{t.note}</FieldLabel>
                    <Textarea
                        id="reason"
                        rows={3}
                        aria-invalid={reasonError ? true : undefined}
                        value={form.data.reason}
                        onChange={(event) => form.setData('reason', event.target.value)}
                    />
                    {reasonError ? <FieldError>{reasonError}</FieldError> : null}
                </Field>
                <div className="flex flex-wrap gap-2">
                    <Button type="submit" disabled={form.processing}>
                        {number === null ? t.commitNew : fill(t.commit, { number: number + 1 })}
                    </Button>
                    <Link href={recordHref(ehrId, 'access')} className={buttonVariants({ variant: 'outline' })}>
                        {t.cancel}
                    </Link>
                </div>
            </form>
            <AddDirective
                open={adding}
                onOpenChange={setAdding}
                onAdd={(row) => form.setData('directives', [...rows, row])}
            />
        </>
    );
}

/** The form that commits a record's next access settings, from the canvas's Edit access settings. */
export default function RecordAccessEdit({ ehrId, record, settings, now }: Readonly<Props>) {
    const t = useViewerMessages().access;
    const body = () => {
        if (settings.state === 'failed') return <FailureNote failure={settings.failure} />;
        const value = settings.value;
        if (value.kind !== 'directives' || value.version === null) {
            return <p className="text-muted-foreground text-sm">{t.schemeError}</p>;
        }
        return <EditForm ehrId={ehrId} version={value.version} number={value.number} stored={value.directives} />;
    };
    return (
        <>
            <Head title={t.editTitle} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="access" now={now} />
                <div className="flex flex-col gap-1">
                    <Link href={recordHref(ehrId, 'access')} className="text-muted-foreground text-sm hover:underline">
                        ‹ {t.title}
                    </Link>
                    <h2 className="text-xl font-semibold">{t.editTitle}</h2>
                    <p className="text-muted-foreground text-sm">{t.editLine}</p>
                </div>
                {body()}
            </div>
        </>
    );
}

RecordAccessEdit.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'accessEdit' },
    ],
});

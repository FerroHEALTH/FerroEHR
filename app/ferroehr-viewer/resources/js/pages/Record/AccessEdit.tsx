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
    ConfirmDialog,
    Field,
    FieldError,
    FieldLabel,
    Input,
    Switch,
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

import { AddDirective } from '@/components/AddDirective';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { useDirectiveWords } from '@/lib/access';
import { posted, useConsequences, type DirectiveRow } from '@/lib/directive';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type {
    AccessDirective,
    AccessSettings,
    DataChoices,
    DocumentKind,
    MarkChoice,
    Part,
    PatientRow,
} from '@/types/view';

/** The page's props (`handlers::access_settings::edit`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    settings: Part<AccessSettings>;
    documents: Part<MarkChoice[]>;
    kinds: Part<DocumentKind[]>;
    data: Part<DataChoices>;
    now: string;
};

/** The form over settings the viewer reads: the directives to keep, rename, remove or add, and the note. */
function EditForm({
    ehrId,
    version,
    number,
    stored,
    documents,
    kinds,
    data,
}: Readonly<{
    ehrId: string;
    version: string;
    number: number | null;
    stored: AccessDirective[];
    documents: MarkChoice[];
    kinds: DocumentKind[];
    data: DataChoices;
}>) {
    const t = useViewerMessages().access;
    const words = useDirectiveWords();
    const d = useViewerMessages().directive;
    const consequences = useConsequences(documents, kinds, data);
    const [adding, setAdding] = useState(false);
    const [checking, setChecking] = useState(false);
    const form = useForm<{ version: string; directives: DirectiveRow[]; reason: string }>({
        version,
        directives: stored.map((directive, kept) => ({ kept, name: directive.name, emergency: directive.emergency })),
        reason: '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const rows = form.data.directives;
    const change = (at: number, row: DirectiveRow) =>
        form.setData(
            'directives',
            rows.map((current, index) => (index === at ? row : current)),
        );
    const submit = (event: FormEvent) => {
        event.preventDefault();
        setChecking(true);
    };
    const commit = () => {
        form.transform((data) => ({ ...data, directives: data.directives.map(posted) }));
        form.put(recordHref(ehrId, 'access'), { onFinish: () => setChecking(false) });
    };
    const { changes, hides } = consequences(stored, rows);
    const rowError = Object.keys(errors).some((key) => key.startsWith('directives.'))
        ? t.directiveErrors.name
        : undefined;
    const directiveError = errors.directives ? t.directiveErrors[errors.directives] : rowError;
    const reasonError = errors.reason ? t.reasonErrors[errors.reason] : undefined;
    const shown = (row: DirectiveRow): Pick<AccessDirective, 'kind' | 'effect' | 'from' | 'until'> =>
        (row.kept === undefined ? undefined : stored[row.kept]) ?? {
            kind: row.kind ?? '',
            effect: row.effect ?? '',
            from: row.from || null,
            until: row.until || null,
        };
    const covered = (row: DirectiveRow) => {
        const directive = row.kept === undefined ? undefined : stored[row.kept];
        if (directive) return words.covers(directive);
        if (row.covers === 'documents')
            return documents
                .filter((one) => row.documents?.includes(one.voId))
                .map((one) => one.name)
                .join(', ');
        if (row.covers === 'kinds')
            return kinds
                .filter((one) => row.kinds?.includes(one.id))
                .map((one) => one.name)
                .join(', ');
        if (row.covers === 'categories' || row.covers === 'sensitivities') {
            const ids = row[row.covers];
            return data[row.covers]
                .filter((one) => ids?.includes(one.id))
                .map(words.data)
                .join(', ');
        }
        return t.wholeRecord;
    };
    const named = (row: DirectiveRow) => {
        const directive = row.kept === undefined ? undefined : stored[row.kept];
        if (directive) return words.names(directive);
        const list = (parties: DirectiveRow['names']) => (parties ?? []).map((party) => party.name).join(', ');
        return [list(row.names) || t.everyone, row.except?.length ? fill(t.exceptFor, { who: list(row.except) }) : null]
            .filter((one) => one !== null)
            .join(' · ');
    };
    return (
        <>
            <form onSubmit={submit} noValidate className="flex flex-col gap-6">
                <RefusalAlert code={errors.cdr} />
                {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                {errors.scheme ? <FieldError>{t.schemeError}</FieldError> : null}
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
                                    const covers = covered(row);
                                    const names = named(row);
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
            <ConfirmDialog
                open={checking}
                onOpenChange={setChecking}
                title={d.review}
                description={d.reviewLine}
                confirmLabel={d.commit}
                onConfirm={commit}
                processing={form.processing}
            >
                <div className="flex max-h-[50dvh] flex-col gap-4 overflow-y-auto text-sm">
                    {changes.length === 0 ? <p>{d.reviewNone}</p> : null}
                    {changes.map((one, index) => (
                        <div key={`${index} ${one.name}`} className="flex flex-col gap-1">
                            <p className="font-medium [overflow-wrap:anywhere]">{one.name}</p>
                            {one.lines.map((line) => (
                                <p key={line} className="[overflow-wrap:anywhere]">
                                    {line}
                                </p>
                            ))}
                        </div>
                    ))}
                    {hides ? (
                        <Alert>
                            <AlertDescription>{d.care}</AlertDescription>
                        </Alert>
                    ) : null}
                </div>
            </ConfirmDialog>
            <AddDirective
                documents={documents}
                kinds={kinds}
                data={data}
                open={adding}
                onOpenChange={setAdding}
                onAdd={(row) => form.setData('directives', [...rows, row])}
            />
        </>
    );
}

/** The form that commits a record's next access settings, from the canvas's Edit access settings. */
export default function RecordAccessEdit({ ehrId, record, settings, documents, kinds, data, now }: Readonly<Props>) {
    const t = useViewerMessages().access;
    const body = () => {
        if (settings.state === 'failed') return <FailureNote failure={settings.failure} />;
        const value = settings.value;
        if (value.kind !== 'directives' || value.version === null) {
            return <p className="text-muted-foreground text-sm">{t.schemeError}</p>;
        }
        return (
            <EditForm
                ehrId={ehrId}
                version={value.version}
                number={value.number}
                stored={value.directives}
                documents={documents.state === 'read' ? documents.value : []}
                kinds={kinds.state === 'read' ? kinds.value : []}
                data={data.state === 'read' ? data.value : { categories: [], sensitivities: [] }}
            />
        );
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
                {documents.state === 'failed' ? <FailureNote failure={documents.failure} /> : null}
                {kinds.state === 'failed' ? <FailureNote failure={kinds.failure} /> : null}
                {data.state === 'failed' ? <FailureNote failure={data.failure} /> : null}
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

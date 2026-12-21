// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    DefinitionList,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    SwitchField,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    Textarea,
    useFormat,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { SubjectMask } from '@/components/SubjectMask';
import { useViewerMessages } from '@/lang';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { EhrFacts, EhrStatusView, Part, PatientRow, Revision } from '@/types/view';

/** The page's props (`handlers::status::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow>;
    status: Part<EhrStatusView>;
    ehr: Part<EhrFacts>;
    revisions: Part<Revision[]>;
    now: string;
};

/**
 * The sheet that saves a new version of the status: the two switches, the subject's namespace and a
 * new subject id, which stays empty to keep the stored one, and the reason for the change.
 */
function EditStatus({
    ehrId,
    status,
    open,
    onOpenChange,
}: Readonly<{ ehrId: string; status: EhrStatusView; open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().ehrStatus;
    const form = useForm({
        version: status.version ?? '',
        queryable: status.queryable,
        modifiable: status.modifiable,
        namespace: status.namespace ?? '',
        subject: '',
        reason: '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(recordHref(ehrId, 'status'), { onSuccess: () => onOpenChange(false) });
    };
    const reasonError = errors.reason ? t.reasonErrors[errors.reason] : undefined;
    const subjectError = errors.subject ? t.subjectErrors[errors.subject] : undefined;
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent size="md">
                <form onSubmit={submit} noValidate className="flex h-full flex-col">
                    <SheetHeader>
                        <SheetTitle>{t.sheetTitle}</SheetTitle>
                        <SheetDescription>
                            {status.number === null
                                ? t.savesNew
                                : fill(t.saves, { next: status.number + 1, current: status.number })}
                        </SheetDescription>
                    </SheetHeader>
                    <FieldGroup className="flex-1 overflow-y-auto px-4">
                        <RefusalAlert code={errors.cdr} />
                        {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                        <SwitchField
                            name="queryable"
                            label={t.queryable}
                            description={t.queryableLine}
                            checked={form.data.queryable}
                            onChange={(checked) => form.setData('queryable', checked)}
                        />
                        <SwitchField
                            name="modifiable"
                            label={t.modifiable}
                            description={t.modifiableLine}
                            checked={form.data.modifiable}
                            onChange={(checked) => form.setData('modifiable', checked)}
                        />
                        <Field>
                            <FieldLabel htmlFor="namespace">{t.namespace}</FieldLabel>
                            <Input
                                id="namespace"
                                className="font-mono"
                                autoComplete="off"
                                value={form.data.namespace}
                                onChange={(event) => form.setData('namespace', event.target.value)}
                            />
                        </Field>
                        <Field data-invalid={subjectError ? true : undefined}>
                            <FieldLabel htmlFor="subject">{t.subjectId}</FieldLabel>
                            <Input
                                id="subject"
                                className="font-mono"
                                autoComplete="off"
                                placeholder={status.hasSubject ? t.subjectKept : undefined}
                                aria-invalid={subjectError ? true : undefined}
                                value={form.data.subject}
                                onChange={(event) => form.setData('subject', event.target.value)}
                            />
                            <FieldDescription>{t.subjectLine}</FieldDescription>
                            {subjectError ? <FieldError>{subjectError}</FieldError> : null}
                        </Field>
                        <Field data-invalid={reasonError ? true : undefined}>
                            <FieldLabel htmlFor="reason">{t.reason}</FieldLabel>
                            <Textarea
                                id="reason"
                                rows={3}
                                aria-invalid={reasonError ? true : undefined}
                                value={form.data.reason}
                                onChange={(event) => form.setData('reason', event.target.value)}
                            />
                            {reasonError ? <FieldError>{reasonError}</FieldError> : null}
                        </Field>
                    </FieldGroup>
                    <SheetFooter className="flex-row">
                        <Button type="submit" disabled={form.processing}>
                            {t.save}
                        </Button>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                    </SheetFooter>
                </form>
            </SheetContent>
        </Sheet>
    );
}

/**
 * A record's `EHR_STATUS`: whether it is queryable and modifiable, its subject masked, the EHR's id,
 * creation and system, and every version of the status, newest first; Edit status opens the sheet.
 */
export default function RecordStatus({ ehrId, record, status, ehr, revisions, now }: Readonly<Props>) {
    const t = useViewerMessages().ehrStatus;
    const { moment } = useFormat();
    const [editing, setEditing] = useState(false);
    const shown = status.state === 'read' ? status.value : null;
    const latest = revisions.state === 'read' ? revisions.value[0] : undefined;
    const patient = record.state === 'read' ? record.value : null;
    const subject =
        patient?.subjectLast != null ? (
            <span className="inline-flex flex-wrap items-center gap-1">
                {shown?.namespace ? <span className="font-mono">{shown.namespace} /</span> : null}
                <SubjectMask record={{ ...patient, subjectLast: patient.subjectLast }} />
            </span>
        ) : (
            t.none
        );
    // A version the CDR committed itself names no committer, so the page names the system it ran on.
    const systemName = ehr.state === 'read' ? ehr.value.system : t.system;
    const yesNo = (value: boolean) => (value ? t.yes : t.no);
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader
                    ehrId={ehrId}
                    record={record}
                    active="status"
                    now={now}
                    primary={
                        shown ? (
                            <Button type="button" onClick={() => setEditing(true)}>
                                {t.edit}
                            </Button>
                        ) : undefined
                    }
                />
                {status.state === 'failed' ? (
                    <FailureNote failure={status.failure} />
                ) : (
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.title}</CardTitle>
                            {latest?.commit ? (
                                <CardDescription>
                                    {fill(t.versionLine, {
                                        number: latest.number ?? '',
                                        date: moment(latest.commit.committed),
                                        committer: latest.commit.committer ?? systemName,
                                    })}
                                </CardDescription>
                            ) : null}
                        </CardHeader>
                        <CardContent>
                            <DefinitionList
                                items={[
                                    { id: 'queryable', label: t.queryable, value: yesNo(status.value.queryable) },
                                    { id: 'modifiable', label: t.modifiable, value: yesNo(status.value.modifiable) },
                                    { id: 'subject', label: t.subject, value: subject },
                                    {
                                        id: 'ehr',
                                        label: t.ehrId,
                                        value: <code className="font-mono break-all">{ehrId}</code>,
                                    },
                                    ...(ehr.state === 'read'
                                        ? [
                                              { id: 'created', label: t.created, value: moment(ehr.value.created) },
                                              {
                                                  id: 'system',
                                                  label: t.systemId,
                                                  value: <span className="font-mono">{ehr.value.system}</span>,
                                              },
                                          ]
                                        : []),
                                    { id: 'other', label: t.otherDetails, value: status.value.otherDetails ?? t.none },
                                ]}
                            />
                            {ehr.state === 'failed' ? <FailureNote failure={ehr.failure} /> : null}
                        </CardContent>
                    </Card>
                )}
                <Card className="min-w-0">
                    <CardHeader>
                        <CardTitle>{t.versions}</CardTitle>
                    </CardHeader>
                    <CardContent className="overflow-x-auto">
                        {revisions.state === 'failed' ? (
                            <FailureNote failure={revisions.failure} />
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.version}</TableHead>
                                        <TableHead>{t.committed}</TableHead>
                                        <TableHead>{t.committer}</TableHead>
                                        <TableHead>{t.change}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {revisions.value.map((revision) => (
                                        <TableRow key={revision.uid}>
                                            <TableCell className="font-medium tabular-nums">
                                                {revision.number === null ? '' : `v${revision.number}`}
                                            </TableCell>
                                            <TableCell className="whitespace-nowrap">
                                                {revision.commit ? moment(revision.commit.committed) : ''}
                                            </TableCell>
                                            <TableCell>{revision.commit?.committer ?? systemName}</TableCell>
                                            <TableCell className="whitespace-normal">
                                                {revision.commit
                                                    ? (revision.commit.description ??
                                                      t.changes[revision.commit.change] ??
                                                      revision.commit.change)
                                                    : ''}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
            </div>
            {shown ? (
                <EditStatus
                    key={shown.version ?? ''}
                    ehrId={ehrId}
                    status={shown}
                    open={editing}
                    onOpenChange={setEditing}
                />
            ) : null}
        </>
    );
}

RecordStatus.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'status' },
    ],
});

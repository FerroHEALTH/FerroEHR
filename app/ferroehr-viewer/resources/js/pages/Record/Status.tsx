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
    FieldError,
    FieldGroup,
    FieldLabel,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    Textarea,
    useFormat,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { OtherDetails } from '@/components/OtherDetails';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { StateField } from '@/components/StateField';
import { StatusFields } from '@/components/StatusFields';
import { SubjectMask } from '@/components/SubjectMask';
import { VersionsCard } from '@/components/VersionsCard';
import { useViewerMessages } from '@/lang';
import { useCommitter } from '@/lib/committer';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { keptStateOf } from '@/lib/lifecycle';
import type { FrameProps } from '@/types/global';
import type { EhrStatusView, LifecycleStates, Part, PatientRow, Revision } from '@/types/view';

/** The facts of a record's `EHR` (`views::status::EhrFacts`). */
type EhrFacts = { created: string; system: string };

/** The page's props (`handlers::status::show`). */
type Props = {
    ehrId: string;
    record: Part<PatientRow> | null;
    status: Part<EhrStatusView>;
    /** `null` for a status that did not read. */
    states: Part<LifecycleStates> | null;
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
    states,
    open,
    onOpenChange,
}: Readonly<{
    ehrId: string;
    status: EhrStatusView;
    states: Props['states'];
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    const t = useViewerMessages().ehrStatus;
    const form = useForm({
        version: status.version ?? '',
        queryable: status.queryable,
        modifiable: status.modifiable,
        namespace: status.namespace ?? '',
        subject: '',
        lifecycle: keptStateOf(states),
        reason: '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(recordHref(ehrId, 'status'), { onSuccess: () => onOpenChange(false) });
    };
    const reasonError = errors.reason ? t.reasonErrors[errors.reason] : undefined;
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
                        <StatusFields
                            value={form.data}
                            hasSubject={status.hasSubject}
                            error={errors.subject}
                            onChange={(change) => form.setData((data) => ({ ...data, ...change }))}
                        />
                        <StateField
                            states={states}
                            value={form.data.lifecycle}
                            error={errors.lifecycle}
                            onChange={(lifecycle) => form.setData('lifecycle', lifecycle)}
                        />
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
export default function RecordStatus({ ehrId, record, status, states, ehr, revisions, now }: Readonly<Props>) {
    const t = useViewerMessages().ehrStatus;
    const { moment } = useFormat();
    const committerOf = useCommitter();
    const [editing, setEditing] = useState(false);
    const shown = status.state === 'read' ? status.value : null;
    const latest = revisions.state === 'read' ? revisions.value[0] : undefined;
    const patient = record?.state === 'read' ? record.value : null;
    const subject =
        patient?.subjectLast != null ? (
            <span className="inline-flex flex-wrap items-center gap-1">
                {shown?.namespace ? <span className="font-mono">{shown.namespace} /</span> : null}
                <SubjectMask record={{ ...patient, subjectLast: patient.subjectLast }} />
            </span>
        ) : shown?.hasSubject ? (
            // The masked id comes with whom the record is about, which the CDR did not tell.
            <span>
                {shown.namespace ? <span className="font-mono">{shown.namespace} / </span> : null}
                {t.subjectUnread}
            </span>
        ) : (
            t.none
        );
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
                                        committer: committerOf(latest.commit),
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
                                    {
                                        id: 'other',
                                        label: t.otherDetails,
                                        value: <OtherDetails document={status.value.otherDetails} />,
                                    },
                                ]}
                            />
                            {ehr.state === 'failed' ? <FailureNote failure={ehr.failure} /> : null}
                        </CardContent>
                    </Card>
                )}
                <VersionsCard revisions={revisions} />
            </div>
            {shown ? (
                <EditStatus
                    key={shown.version ?? ''}
                    states={states}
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
        props.record?.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'status' },
    ],
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { Alert, AlertDescription, AlertTitle, ConfirmDialog, LoggedNote, PageTabs, StatusBadge } from '@ferrohealth/ui';
import { router, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { ArchivedNote } from '@/components/ArchivedNote';
import { FailureNote } from '@/components/FailureNote';
import { PageHeader } from '@/components/PageHeader';
import { ReasonHolds } from '@/components/ReasonHolds';
import { RefusalAlert, failureOf } from '@/components/RefusalAlert';
import { SubjectMask } from '@/components/SubjectMask';
import { useViewerMessages } from '@/lang';
import { archivedSince, copyEhrId, ehrSize, recordHref, saveExtract } from '@/lib/ehr';
import { fill, initials } from '@/lib/format';
import { offeredTo, useReach } from '@/lib/reach';
import { ageAt } from '@/lib/recorded';
import { useRecorded } from '@/lib/use-recorded';
import { recordTabs, type RecordView } from '@/lib/record-tabs';
import type { Failure, Part, PatientRow } from '@/types/view';

/** The facts every page of a record leads with (`views::patients::Head`). A phone leaves the namespace out beside a name. */
function Facts({ record, now }: Readonly<{ record: PatientRow; now: string }>) {
    const t = useViewerMessages().record;
    const { day } = useRecorded();
    const beside = record.name === null ? '' : 'hidden sm:inline';
    const age = record.birthDate ? ageAt(record.birthDate, now) : null;
    const facts = [
        record.sex,
        record.birthDate
            ? fill(age === null ? t.born : t.bornAged, { date: day(record.birthDate), age: age ?? '' })
            : null,
    ].filter((fact): fact is string => fact !== null);
    return (
        <span className="text-muted-foreground inline-flex flex-wrap items-center gap-x-1.5 gap-y-1">
            {facts.map((fact) => (
                <span key={fact}>{fact} ·</span>
            ))}
            {record.subjectLast !== null ? (
                <span className="inline-flex flex-wrap items-center gap-1">
                    <span className={beside}>{t.subject}</span>
                    {record.namespace ? <span className={beside}>{record.namespace} /</span> : null}
                    <SubjectMask record={{ ...record, subjectLast: record.subjectLast }} />
                    <span className="hidden sm:inline">·</span>
                </span>
            ) : null}
            {/* A phone writes the facts and the masked subject only, as the canvas EHR-Phone draws them. */}
            <span className="hidden sm:inline">
                {t.ehr}{' '}
                <code className="font-mono" title={record.ehrId}>
                    {record.ehrId.slice(0, 8)}…
                </code>
            </span>
        </span>
    );
}

/** A launch FerroSMART did not register, in words, with its status where it answered one. */
function LaunchAlert({ code }: Readonly<{ code: string | undefined }>) {
    const t = useViewerMessages();
    if (code === undefined) return null;
    const failure = code === 'unknown' ? null : failureOf(code);
    return (
        <Alert variant="destructive">
            <AlertTitle>{t.record.launchFailed}</AlertTitle>
            <AlertDescription>
                {failure === null
                    ? t.record.launchUnknown
                    : failure.status === null
                      ? t.failure.unreachable
                      : fill(t.failure.status ?? '', { status: failure.status })}
            </AlertDescription>
        </Alert>
    );
}

/**
 * The head every page of a record shares: the patient's name, the status badges, the facts line with
 * the masked subject and Reveal, the line that the view is logged, the record's actions and its tabs.
 */
export function RecordHeader({
    ehrId,
    record,
    active,
    now,
    primary,
}: Readonly<{
    ehrId: string;
    /** Whom the record is about, `null` for a record the patient list leaves out. */
    record: Part<PatientRow> | null;
    active: RecordView;
    now: string;
    /** The one primary action of the view, drawn in the header. */
    primary?: ReactNode;
}>) {
    const messages = useViewerMessages();
    const t = messages.record;
    const reach = useReach();
    const { errors, launchApps } = usePage().props as {
        errors?: Partial<Record<string, string>>;
        launchApps?: { name: string; clientId: string }[];
    };
    const [deleting, setDeleting] = useState(false);
    const [size, setSize] = useState<number | null>(null);
    const [processing, setProcessing] = useState(false);
    const [exportFailure, setExportFailure] = useState<Failure | null>(null);
    const [moving, setMoving] = useState(false);
    const archived = record === null ? null : archivedSince(record);
    const move = () =>
        router.post(
            recordHref(ehrId, 'archive'),
            { way: archived === null ? 'archive' : 'restore' },
            {
                onStart: () => setProcessing(true),
                onFinish: () => {
                    setProcessing(false);
                    setMoving(false);
                },
            },
        );
    const save = () => {
        setExportFailure(null);
        void saveExtract(ehrId).then(setExportFailure);
    };
    const askDelete = () => {
        setDeleting(true);
        void ehrSize(ehrId).then(setSize);
    };
    const remove = () =>
        router.delete(recordHref(ehrId), {
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                setDeleting(false);
            },
        });
    const tabs = (
        <>
            <ReasonHolds ehrId={ehrId} />
            <PageTabs
                label={t.views}
                tabs={recordTabs.filter(offeredTo(reach, active)).map((tab) => ({
                    title: tab.title(messages),
                    href: recordHref(ehrId, tab.view),
                    isActive: active === tab.key,
                }))}
            />
            <p className="text-muted-foreground text-xs">{t.readable}</p>
        </>
    );
    if (record === null) {
        return (
            <div className="flex flex-col gap-4">
                <RefusalAlert code={errors?.cdr} />
                <PageHeader title={t.unlisted} description={t.unlistedLine} />
                {tabs}
            </div>
        );
    }
    if (record.state === 'failed') {
        return (
            <div className="flex flex-col gap-4">
                <FailureNote failure={record.failure} explain={{ 403: fill(t.refusedLine, { ehr: ehrId }) }} />
                {tabs}
            </div>
        );
    }
    const patient = record.value;
    const untold = patient.nameUnknown ? messages.nameUnknown[patient.nameUnknown] : null;
    return (
        <div className="flex flex-col gap-4">
            <RefusalAlert code={errors?.cdr} />
            <LaunchAlert code={errors?.launch} />
            {exportFailure ? <FailureNote failure={exportFailure} /> : null}
            <PageHeader
                title={patient.name ?? untold?.title ?? t.nameless}
                avatar={initials(patient.name)}
                description={<Facts record={patient} now={now} />}
                primary={primary}
                more={[
                    { id: 'copy', label: t.copyEhrId, onSelect: () => copyEhrId(ehrId, t.copied) },
                    ...(launchApps ?? []).map((app) => ({
                        id: `launch-${app.clientId}`,
                        label: fill(t.launch, { app: app.name }),
                        onSelect: () => router.post(recordHref(ehrId, 'launch'), { app: app.clientId }),
                    })),
                    { id: 'export', label: t.export, onSelect: save },
                    archived === null
                        ? { id: 'archive', label: t.archive, onSelect: () => setMoving(true) }
                        : { id: 'restore', label: t.restore, onSelect: () => setMoving(true) },
                    { id: 'delete', label: t.delete, destructive: true, onSelect: askDelete },
                ]}
            >
                {patient.name === null ? (
                    <p className="text-muted-foreground text-sm">
                        {untold?.line ?? (patient.subjectLast === null ? t.noSubject : t.noPerson)}
                    </p>
                ) : null}
                <div className="flex flex-wrap items-center gap-2">
                    <StatusBadge tone={patient.queryable ? 'ok' : 'warn'}>
                        {patient.queryable ? t.queryable : t.notQueryable}
                    </StatusBadge>
                    <StatusBadge tone={patient.modifiable ? 'ok' : 'warn'}>
                        {patient.modifiable ? t.modifiable : t.notModifiable}
                    </StatusBadge>
                    <LoggedNote className="sm:ml-auto">{t.logged}</LoggedNote>
                </div>
            </PageHeader>
            {tabs}
            {archived === null ? null : <ArchivedNote since={archived} />}
            <ConfirmDialog
                open={deleting}
                onOpenChange={setDeleting}
                title={t.deleteTitle}
                description={size === null ? t.deleteLineAll : fill(t.deleteLine, { count: size })}
                confirmLabel={t.deleteConfirm}
                onConfirm={remove}
                destructive
                typeToConfirm={ehrId.slice(0, 8)}
                typeToConfirmLabel={t.deleteType}
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.deleteRole}</p>
            </ConfirmDialog>
            <ConfirmDialog
                open={moving}
                onOpenChange={setMoving}
                title={archived === null ? t.archiveTitle : t.restoreTitle}
                description={archived === null ? t.archiveLine : t.restoreLine}
                confirmLabel={archived === null ? t.archiveConfirm : t.restoreConfirm}
                onConfirm={move}
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.moveRole}</p>
            </ConfirmDialog>
        </div>
    );
}

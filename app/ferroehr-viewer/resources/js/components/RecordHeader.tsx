// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    ConfirmDialog,
    LoggedNote,
    PageHeader,
    PageTabs,
    StatusBadge,
    dateWriter,
    useLocale,
    utcDay,
} from '@ferrohealth/ui';
import { router, usePage } from '@inertiajs/react';
import { useState, type ReactNode } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert, failureOf } from '@/components/RefusalAlert';
import { SubjectMask } from '@/components/SubjectMask';
import { useViewerMessages } from '@/lang';
import { copyEhrId, recordHref } from '@/lib/ehr';
import { fill, initials } from '@/lib/format';
import type { Part, PatientRow } from '@/types/view';

/** The views of a record that are built, each its own page. */
type RecordView =
    | 'summary'
    | 'compositions'
    | 'problems'
    | 'medication'
    | 'results'
    | 'status'
    | 'contributions'
    | 'tags'
    | 'accessLog';

/** The whole years from the calendar day `birthDate` to the day of the instant `now`, in UTC. */
function age(birthDate: string, now: string): number {
    const born = utcDay(birthDate);
    const today = new Date(now);
    const years = today.getUTCFullYear() - born.getUTCFullYear();
    const before =
        today.getUTCMonth() < born.getUTCMonth() ||
        (today.getUTCMonth() === born.getUTCMonth() && today.getUTCDate() < born.getUTCDate());
    return before ? years - 1 : years;
}

/** The facts every page of a record leads with (`views::patients::Row`). */
function Facts({ record, now }: Readonly<{ record: PatientRow; now: string }>) {
    const t = useViewerMessages().record;
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A date of birth is a calendar day, so it is written in no time zone of its own.
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    const facts = [
        record.sex,
        record.birthDate
            ? fill(t.bornAged, { date: day.date(utcDay(record.birthDate)), age: age(record.birthDate, now) })
            : null,
    ].filter((fact): fact is string => fact !== null);
    return (
        <span className="text-muted-foreground inline-flex flex-wrap items-center gap-x-1.5 gap-y-1">
            {facts.map((fact) => (
                <span key={fact}>{fact} ·</span>
            ))}
            {record.subjectLast !== null ? (
                <span className="inline-flex flex-wrap items-center gap-1">
                    <span className="hidden sm:inline">{t.subject}</span>
                    {record.namespace ? <span className="hidden sm:inline">{record.namespace} /</span> : null}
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
                      ? t.failure.unreachableWrite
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
    record: Part<PatientRow>;
    active: RecordView;
    now: string;
    /** The one primary action of the view, drawn in the header. */
    primary?: ReactNode;
}>) {
    const t = useViewerMessages().record;
    const { errors, launchApps } = usePage().props as {
        errors?: Partial<Record<string, string>>;
        launchApps?: { name: string; clientId: string }[];
    };
    const [deleting, setDeleting] = useState(false);
    const [processing, setProcessing] = useState(false);
    const remove = () =>
        router.delete(recordHref(ehrId), {
            onStart: () => setProcessing(true),
            onFinish: () => {
                setProcessing(false);
                setDeleting(false);
            },
        });
    const tabs = (
        <PageTabs
            label={t.views}
            tabs={[
                { title: t.summary, href: recordHref(ehrId), isActive: active === 'summary' },
                {
                    title: t.compositions,
                    href: recordHref(ehrId, 'compositions'),
                    isActive: active === 'compositions',
                },
                { title: t.problems, href: recordHref(ehrId, 'problems'), isActive: active === 'problems' },
                { title: t.medication, href: recordHref(ehrId, 'medication'), isActive: active === 'medication' },
                { title: t.results, href: recordHref(ehrId, 'results'), isActive: active === 'results' },
                { title: t.status, href: recordHref(ehrId, 'status'), isActive: active === 'status' },
                {
                    title: t.contributions,
                    href: recordHref(ehrId, 'contributions'),
                    isActive: active === 'contributions',
                },
                { title: t.tags, href: recordHref(ehrId, 'tags'), isActive: active === 'tags' },
                {
                    title: t.accessLog,
                    href: recordHref(ehrId, 'access-log'),
                    isActive: active === 'accessLog',
                },
            ]}
        />
    );
    if (record.state === 'failed') {
        return (
            <div className="flex flex-col gap-4">
                <FailureNote failure={record.failure} />
                {tabs}
            </div>
        );
    }
    const patient = record.value;
    return (
        <div className="flex flex-col gap-4">
            <RefusalAlert code={errors?.cdr} />
            <LaunchAlert code={errors?.launch} />
            <PageHeader
                title={patient.name ?? t.noCard}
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
                    { id: 'delete', label: t.delete, destructive: true, onSelect: () => setDeleting(true) },
                ]}
            >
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
            <ConfirmDialog
                open={deleting}
                onOpenChange={setDeleting}
                title={t.deleteTitle}
                description={fill(t.deleteLine, { count: patient.compositions })}
                confirmLabel={t.deleteConfirm}
                onConfirm={remove}
                destructive
                typeToConfirm={ehrId.slice(0, 8)}
                typeToConfirmLabel={t.deleteType}
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.deleteRole}</p>
            </ConfirmDialog>
        </div>
    );
}

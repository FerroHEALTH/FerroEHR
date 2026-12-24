// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Badge,
    Button,
    Card,
    CardAction,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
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
    StatusBadge,
    type Tone,
} from '@ferrohealth/ui';
import { Head, Link, router, useForm, usePage } from '@inertiajs/react';
import { ChevronLeft } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { CareRoleField, type OfferedRoles } from '@/components/CareRoleField';
import { FailureNote } from '@/components/FailureNote';
import { RecordHeader } from '@/components/RecordHeader';
import { RefusalAlert } from '@/components/RefusalAlert';
import { VersionsCard } from '@/components/VersionsCard';
import { useViewerMessages } from '@/lang';
import { readCareRoles } from '@/lib/care';
import { useRecorded } from '@/lib/use-recorded';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import { partyHref } from '@/lib/party';
import type { FrameProps } from '@/types/global';
import type { CareRole, Part, RecordHead, Revision } from '@/types/view';

/** One care relationship and what the form that changes it starts from (`views::care::Detail`). */
type CareDetail = {
    uid: string | null;
    carer: Part<string>;
    carerUid: string | null;
    role: { text: string; code: string | null } | null;
    terminology: string | null;
    provider: { issuer: string | null; id: string } | null;
    from: string | null;
    until: string | null;
    fromDay: string | null;
    untilDay: string | null;
    path: 'direct' | 'team';
    state: 'live' | 'planned' | 'ended';
};

/** The page's props (`handlers::care_one::show`). */
type Props = {
    ehrId: string;
    uid: string;
    record: Part<RecordHead>;
    relationship: Part<CareDetail>;
    revisions: Part<Revision[]>;
    now: string;
};

/** The tone each state of a relationship takes. */
const tones: Record<CareDetail['state'], Tone> = { live: 'ok', planned: 'info', ended: 'neutral' };

/** The stored care role as the picker takes one, `null` for a role without a code. */
function storedRole({ role, terminology }: CareDetail): CareRole | null {
    return role?.code && terminology ? { text: role.text, code: role.code, terminology } : null;
}

/** The sheet that saves a new role or period; what stays as it is goes back as the CDR sent it. */
function ChangeForm({
    href,
    relationship,
    offered,
    onClose,
}: Readonly<{ href: string; relationship: CareDetail; offered: OfferedRoles; onClose: () => void }>) {
    const messages = useViewerMessages();
    const t = messages.careRelationship;
    const care = messages.care;
    const { day: written } = useRecorded();
    const [role, setRole] = useState<CareRole | null>(storedRole(relationship));
    const form = useForm({
        version: relationship.uid ?? '',
        role: role?.code ?? '',
        roleText: role?.text ?? '',
        roleTerminology: role?.terminology ?? '',
        from: relationship.fromDay ?? '',
        until: relationship.untilDay ?? '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const error = (field: string) => {
        const code = errors[field];
        return code === undefined ? undefined : (t.errors[code] ?? care.errors[code] ?? code);
    };
    // A bound that is a year or a month is no day the field can hold, so the page says it stays.
    const kept = (stored: string | null, day: string | null) =>
        stored !== null && day === null ? fill(t.kept, { value: written(stored) }) : undefined;
    type Fields = typeof form.data;
    const change = (values: Partial<Fields>) => {
        form.setData((data) => ({ ...data, ...values }));
        form.clearErrors(...(Object.keys(values) as (keyof Fields)[]));
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(href, { preserveScroll: true, onSuccess: onClose });
    };
    return (
        <form onSubmit={submit} noValidate className="flex h-full flex-col">
            <SheetHeader>
                <SheetTitle>{t.changeTitle}</SheetTitle>
                <SheetDescription>{t.changeLine}</SheetDescription>
            </SheetHeader>
            <FieldGroup className="flex-1 overflow-y-auto px-4">
                <RefusalAlert code={errors.cdr} explain={t.refusals} />
                {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                <CareRoleField
                    offered={offered}
                    chosen={role}
                    line={
                        relationship.role && storedRole(relationship) === null
                            ? fill(t.kept, { value: relationship.role.text })
                            : undefined
                    }
                    error={error('role')}
                    onChoose={(chosen) => {
                        setRole(chosen);
                        change({
                            role: chosen?.code ?? '',
                            roleText: chosen?.text ?? '',
                            roleTerminology: chosen?.terminology ?? '',
                        });
                    }}
                />
                <div className="grid gap-4 sm:grid-cols-2">
                    <Field>
                        <FieldLabel htmlFor="care-from">{care.from}</FieldLabel>
                        <Input
                            id="care-from"
                            type="date"
                            value={form.data.from}
                            onChange={(event) => change({ from: event.target.value })}
                        />
                        <FieldDescription>{kept(relationship.from, relationship.fromDay)}</FieldDescription>
                    </Field>
                    <Field data-invalid={error('until') ? true : undefined}>
                        <FieldLabel htmlFor="care-until">{care.until}</FieldLabel>
                        <Input
                            id="care-until"
                            type="date"
                            value={form.data.until}
                            onChange={(event) => change({ until: event.target.value })}
                            aria-invalid={error('until') ? true : undefined}
                        />
                        <FieldDescription>
                            {kept(relationship.until, relationship.untilDay) ?? care.untilLine}
                        </FieldDescription>
                        {error('until') ? <FieldError>{error('until')}</FieldError> : null}
                    </Field>
                </div>
            </FieldGroup>
            <SheetFooter className="flex-row">
                <Button type="submit" disabled={form.processing || !form.isDirty}>
                    {t.save}
                </Button>
                <Button type="button" variant="outline" onClick={onClose}>
                    {care.cancel}
                </Button>
            </SheetFooter>
        </form>
    );
}

/**
 * One care relationship of a record: its facts and versions, the sheet that changes its role or
 * period, and the confirmations that end it now or remove one written in error.
 */
export default function RecordCareRelationship({ ehrId, uid, record, relationship, revisions, now }: Readonly<Props>) {
    const messages = useViewerMessages();
    const t = messages.careRelationship;
    const care = messages.care;
    const { day: written } = useRecorded();
    const { errors } = usePage().props as { errors?: Partial<Record<string, string>> };
    const [asked, setAsked] = useState<'change' | 'end' | 'remove' | null>(null);
    const [processing, setProcessing] = useState(false);
    const [offered, setOffered] = useState<OfferedRoles>(null);
    const href = recordHref(ehrId, `care/${uid}`);
    const shown = relationship.state === 'read' ? relationship.value : null;
    const change = () => {
        setAsked('change');
        if (offered === null || offered.failure) void readCareRoles().then(setOffered);
    };
    const visit = {
        preserveScroll: true,
        onStart: () => setProcessing(true),
        onFinish: () => {
            setProcessing(false);
            setAsked(null);
        },
    };
    const version = { version: shown?.uid ?? '' };
    const carer = shown?.carer.state === 'read' ? shown.carer.value : t.thisCarer;
    const day = (value: string | null) => (value === null ? care.open : written(value));
    // The header says the CDR refused and with which status; a refused period needs a way on too.
    const refusedPeriod = errors?.cdr?.endsWith(':422') ? t.endRefused : null;
    const failed = errors?.version ? t.stale : errors?.end ? t.notBegun : refusedPeriod;
    const facts = (one: CareDetail) => [
        {
            id: 'carer',
            label: care.carer,
            value: one.carerUid ? (
                <Link href={partyHref(one.carerUid)} className="underline-offset-4 hover:underline">
                    {one.carer.state === 'read' ? one.carer.value : care.unreadPlain}
                </Link>
            ) : (
                carer
            ),
        },
        {
            id: 'role',
            label: care.role,
            value: one.role ? (
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    {one.role.text}
                    {one.role.code ? (
                        <Badge variant="outline" className="font-mono">
                            {one.role.code}
                        </Badge>
                    ) : null}
                </span>
            ) : (
                t.none
            ),
        },
        {
            id: 'provider',
            label: care.provider,
            value: one.provider ? (
                <span className="font-mono [overflow-wrap:anywhere]">
                    {one.provider.issuer ? `${one.provider.issuer} / ` : ''}
                    {one.provider.id}
                </span>
            ) : (
                t.none
            ),
        },
        { id: 'period', label: care.period, value: fill(care.span, { from: day(one.from), until: day(one.until) }) },
        { id: 'path', label: care.path, value: care.paths[one.path] ?? '' },
        {
            id: 'state',
            label: care.state,
            value: <StatusBadge tone={tones[one.state]}>{care.states[one.state] ?? ''}</StatusBadge>,
        },
    ];
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <RecordHeader ehrId={ehrId} record={record} active="care" now={now} />
                <Link
                    href={recordHref(ehrId, 'care')}
                    className="text-muted-foreground hover:text-foreground inline-flex w-fit items-center gap-1 text-sm"
                >
                    <ChevronLeft aria-hidden className="size-4" />
                    {t.back}
                </Link>
                {failed && asked !== 'change' ? (
                    <Alert variant="destructive">
                        <AlertDescription>{failed}</AlertDescription>
                    </Alert>
                ) : null}
                {relationship.state === 'failed' ? (
                    <FailureNote failure={relationship.failure} />
                ) : (
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.title}</CardTitle>
                            <CardAction className="flex flex-wrap justify-end gap-2">
                                <Button type="button" variant="outline" size="sm" onClick={change}>
                                    {t.change}
                                </Button>
                                {relationship.value.state === 'live' ? (
                                    <Button type="button" size="sm" onClick={() => setAsked('end')}>
                                        {t.end}
                                    </Button>
                                ) : null}
                            </CardAction>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-4">
                            <DefinitionList items={facts(relationship.value)} />
                            <div className="flex items-center justify-between gap-3 border-t pt-4">
                                <p className="text-muted-foreground text-sm">{t.removeLine}</p>
                                <Button
                                    type="button"
                                    variant="outline"
                                    size="sm"
                                    className="text-destructive"
                                    onClick={() => setAsked('remove')}
                                >
                                    {t.remove}
                                </Button>
                            </div>
                        </CardContent>
                    </Card>
                )}
                <VersionsCard revisions={revisions} system={t.system} created={t.created} />
            </div>
            {shown ? (
                <>
                    <Sheet open={asked === 'change'} onOpenChange={(open) => setAsked(open ? 'change' : null)}>
                        <SheetContent size="md">
                            {asked === 'change' ? (
                                <ChangeForm
                                    href={href}
                                    relationship={shown}
                                    offered={offered}
                                    onClose={() => setAsked(null)}
                                />
                            ) : null}
                        </SheetContent>
                    </Sheet>
                    <ConfirmDialog
                        open={asked === 'end'}
                        onOpenChange={(open) => setAsked(open ? 'end' : null)}
                        title={t.endTitle}
                        description={fill(t.endLine, { carer })}
                        confirmLabel={t.endConfirm}
                        onConfirm={() => router.post(`${href}/end`, version, visit)}
                        processing={processing}
                    />
                    <ConfirmDialog
                        open={asked === 'remove'}
                        onOpenChange={(open) => setAsked(open ? 'remove' : null)}
                        title={t.removeTitle}
                        description={fill(t.removeConfirmLine, { carer })}
                        confirmLabel={t.removeConfirm}
                        onConfirm={() => router.delete(href, { ...visit, data: version })}
                        destructive
                        processing={processing}
                    />
                </>
            ) : null}
        </>
    );
}

RecordCareRelationship.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'patients', href: '/patients' },
        props.record.state === 'read' && props.record.value.name
            ? { title: props.record.value.name, href: recordHref(props.ehrId) }
            : { nav: 'record', href: recordHref(props.ehrId) },
        { nav: 'care', href: recordHref(props.ehrId, 'care') },
        { nav: 'careRelationship' },
    ],
});

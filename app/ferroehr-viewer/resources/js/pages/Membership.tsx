// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    Badge,
    Button,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    ConfirmDialog,
    DefinitionList,
    FieldError,
    FieldGroup,
    LoggedNote,
    PageHeader,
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
import { useState, type FormEvent } from 'react';

import { CareRoleField, type OfferedRoles } from '@/components/CareRoleField';
import { FailureNote } from '@/components/FailureNote';
import { MembershipEffect } from '@/components/MembershipEffect';
import { PeriodFields } from '@/components/PeriodFields';
import { RefusalAlert } from '@/components/RefusalAlert';
import { VersionsCard } from '@/components/VersionsCard';
import { useViewerMessages } from '@/lang';
import { readCareRoles } from '@/lib/care';
import { fill } from '@/lib/format';
import { membershipHref, partyHref } from '@/lib/party';
import { savedBound } from '@/lib/period';
import { useRecorded } from '@/lib/use-recorded';
import type { FrameProps } from '@/types/global';
import type { CareRole, Part, Revision } from '@/types/view';

/** One end of a membership (`views::membership::End`). */
type End = { uid: string; name: string | null };

/** One membership and what the form that changes it starts from (`views::membership::Detail`). */
type MembershipDetail = {
    version: string | null;
    member: End;
    team: End;
    role: { text: string; code: string | null } | null;
    terminology: string | null;
    takesRole: boolean;
    from: string | null;
    until: string | null;
    fromDay: string | null;
    untilDay: string | null;
    state: 'live' | 'planned' | 'ended' | 'unreadable';
    provisioned: boolean;
};

/** The page's props (`handlers::membership::show`). */
type Props = {
    uid: string;
    membership: Part<MembershipDetail>;
    revisions: Part<Revision[]>;
};

/** The tone each state of a membership takes. */
const tones: Record<MembershipDetail['state'], Tone> = {
    live: 'ok',
    planned: 'info',
    ended: 'neutral',
    unreadable: 'warn',
};

/** The stored role as the picker takes one, `null` for none and for a role without a code. */
function storedRole({ role, terminology }: MembershipDetail): CareRole | null {
    return role?.code && terminology ? { text: role.text, code: role.code, terminology } : null;
}

/** The sheet that saves a new role or period; what stays as it is goes back as the CDR sent it. */
function ChangeForm({
    href,
    membership,
    offered,
    onClose,
}: Readonly<{ href: string; membership: MembershipDetail; offered: OfferedRoles; onClose: () => void }>) {
    const t = useViewerMessages().membership;
    const { day: written } = useRecorded();
    const [role, setRole] = useState<CareRole | null>(storedRole(membership));
    const form = useForm({
        version: membership.version ?? '',
        role: role?.code ?? '',
        roleText: role?.text ?? '',
        roleTerminology: role?.terminology ?? '',
        from: membership.fromDay ?? '',
        until: membership.untilDay ?? '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const message = (field: string) => {
        const code = errors[field];
        return code === undefined ? undefined : (t.errors[code] ?? code);
    };
    // A bound that is a year or a month is no day the field can hold, so the page says it stays.
    const kept = (stored: string | null, day: string | null) =>
        stored !== null && day === null ? fill(t.kept, { value: written(stored) }) : undefined;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.put(href, { preserveScroll: true, onSuccess: onClose });
    };
    const moved = form.data.from !== (membership.fromDay ?? '') || form.data.until !== (membership.untilDay ?? '');
    return (
        <form onSubmit={submit} noValidate className="flex h-full flex-col">
            <SheetHeader>
                <SheetTitle>{t.changeTitle}</SheetTitle>
                <SheetDescription>{t.changeLine}</SheetDescription>
            </SheetHeader>
            <FieldGroup className="flex-1 overflow-y-auto px-4">
                <RefusalAlert code={errors.cdr} explain={t.refusals} />
                {errors.version ? <FieldError>{t.stale}</FieldError> : null}
                {errors.lifecycle ? <FieldError>{t.outOfUse}</FieldError> : null}
                {errors.owner ? <FieldError>{t.owned}</FieldError> : null}
                {membership.takesRole ? (
                    <CareRoleField
                        offered={offered}
                        chosen={role}
                        label={t.role}
                        none={t.noRole}
                        line={
                            membership.role && storedRole(membership) === null
                                ? fill(t.kept, { value: membership.role.text })
                                : undefined
                        }
                        error={message('role')}
                        onChoose={(next) => {
                            setRole(next);
                            form.setData((data) => ({
                                ...data,
                                role: next?.code ?? '',
                                roleText: next?.text ?? '',
                                roleTerminology: next?.terminology ?? '',
                            }));
                        }}
                    />
                ) : null}
                <PeriodFields
                    id="membership"
                    from={{
                        label: t.from,
                        value: form.data.from,
                        line: kept(membership.from, membership.fromDay),
                    }}
                    until={{
                        label: t.until,
                        value: form.data.until,
                        line: kept(membership.until, membership.untilDay) ?? t.untilLine,
                        error: message('until'),
                    }}
                    onChange={(days) => {
                        form.setData((data) => ({ ...data, ...days }));
                        form.clearErrors('until');
                    }}
                />
                {moved ? (
                    <MembershipEffect
                        member={membership.member.name ?? t.unnamed}
                        team={membership.team.name ?? t.unnamed}
                        from={savedBound(form.data.from, membership.from, membership.fromDay)}
                        until={savedBound(form.data.until, membership.until, membership.untilDay)}
                    />
                ) : null}
                <p className="text-muted-foreground text-sm">{t.audited}</p>
            </FieldGroup>
            <SheetFooter className="flex-row">
                <Button type="submit" disabled={form.processing || !form.isDirty}>
                    {t.save}
                </Button>
                <Button type="button" variant="outline" onClick={onClose}>
                    {t.cancel}
                </Button>
            </SheetFooter>
        </form>
    );
}

/** The link to one end of the membership. */
function EndLink({ end }: Readonly<{ end: End }>) {
    const t = useViewerMessages().membership;
    return (
        <Link href={partyHref(end.uid)} className="[overflow-wrap:anywhere] underline underline-offset-3">
            {end.name ?? t.unnamed}
        </Link>
    );
}

/** The membership as it stands, with the sheet that changes it and the confirmation that ends it. */
function Membership({ uid, membership }: Readonly<{ uid: string; membership: MembershipDetail }>) {
    const t = useViewerMessages().membership;
    const { day: written } = useRecorded();
    const { errors } = usePage().props as { errors?: Partial<Record<string, string>> };
    const [asked, setAsked] = useState<'change' | 'end' | null>(null);
    const [processing, setProcessing] = useState(false);
    const [offered, setOffered] = useState<OfferedRoles>(null);
    const href = membershipHref(uid);
    const { member, team, role, state, provisioned } = membership;
    const names = { member: member.name ?? t.unnamed, team: team.name ?? t.unnamed };
    const until = membership.until === null ? t.open : written(membership.until);
    // A membership an identity provider keeps has no days at all (RFC 7643 names none).
    const undated = membership.until === null ? t.spanless : fill(t.spanTo, { until });
    const period = membership.from === null ? undated : fill(t.span, { from: written(membership.from), until });
    const failed = errors?.version
        ? t.stale
        : errors?.owner
          ? t.owned
          : errors?.end
            ? t.notBegun
            : errors?.lifecycle
              ? t.outOfUse
              : null;
    const change = () => {
        setAsked('change');
        if (membership.takesRole && (offered === null || offered.failure)) void readCareRoles().then(setOffered);
    };
    const facts = [
        { id: 'member', label: t.member, value: <EndLink end={member} /> },
        { id: 'team', label: t.team, value: <EndLink end={team} /> },
        {
            id: 'role',
            label: t.role,
            value: role ? (
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    {role.text}
                    {role.code ? (
                        <Badge variant="outline" className="font-mono">
                            {role.code}
                        </Badge>
                    ) : null}
                </span>
            ) : (
                t.noRole
            ),
        },
        { id: 'period', label: t.period, value: period },
        { id: 'owner', label: t.owner, value: provisioned ? t.ownerProvider : t.ownerCdr },
    ];
    return (
        <>
            <PageHeader
                title={fill(t.heading, names)}
                primary={
                    provisioned || state === 'ended' ? undefined : (
                        <Button type="button" onClick={change}>
                            {t.change}
                        </Button>
                    )
                }
                secondary={
                    provisioned || state !== 'live' ? undefined : (
                        <Button type="button" variant="outline" onClick={() => setAsked('end')}>
                            {t.end}
                        </Button>
                    )
                }
            >
                <StatusBadge tone={tones[state]}>{t.states[state] ?? ''}</StatusBadge>
            </PageHeader>
            {asked === null ? <RefusalAlert code={errors?.cdr} explain={t.refusals} /> : null}
            {failed && asked === null ? (
                <Alert variant="destructive">
                    <AlertDescription>{failed}</AlertDescription>
                </Alert>
            ) : null}
            {provisioned ? (
                <Alert>
                    <AlertDescription>{t.owned}</AlertDescription>
                </Alert>
            ) : null}
            <Card>
                <CardHeader>
                    <CardTitle>{t.title}</CardTitle>
                </CardHeader>
                <CardContent>
                    <DefinitionList items={facts} />
                </CardContent>
            </Card>
            <Sheet open={asked === 'change'} onOpenChange={(open) => setAsked(open ? 'change' : null)}>
                <SheetContent size="md">
                    {asked === 'change' ? (
                        <ChangeForm
                            href={href}
                            membership={membership}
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
                description={fill(t.endLine, names)}
                confirmLabel={t.endConfirm}
                onConfirm={() =>
                    router.post(
                        `${href}/end`,
                        { version: membership.version ?? '' },
                        {
                            preserveScroll: true,
                            onStart: () => setProcessing(true),
                            onFinish: () => {
                                setProcessing(false);
                                setAsked(null);
                            },
                        },
                    )
                }
                processing={processing}
            >
                <p className="text-muted-foreground text-sm">{t.audited}</p>
            </ConfirmDialog>
        </>
    );
}

/** One membership of a care team or unit, with its versions. */
export default function MembershipPage({ uid, membership, revisions }: Readonly<Props>) {
    const t = useViewerMessages().membership;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                {membership.state === 'failed' ? (
                    <FailureNote failure={membership.failure} />
                ) : (
                    <Membership uid={uid} membership={membership.value} />
                )}
                <VersionsCard revisions={revisions} created={t.created} />
                <LoggedNote>{t.logged}</LoggedNote>
            </div>
        </>
    );
}

MembershipPage.layout = (props: Props): FrameProps => ({
    crumbs: [
        { nav: 'parties', href: '/parties' },
        props.membership.state === 'read' && props.membership.value.member.name
            ? {
                  title: props.membership.value.member.name,
                  href: partyHref(props.membership.value.member.uid, 'relationships'),
              }
            : { nav: 'party' },
        { nav: 'membership' },
    ],
});

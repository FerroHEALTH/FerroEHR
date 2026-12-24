// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    FieldGroup,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { CareRoleField, type OfferedRoles } from '@/components/CareRoleField';
import { MembershipEffect } from '@/components/MembershipEffect';
import { PartyPicker } from '@/components/PartyPicker';
import { PeriodFields } from '@/components/PeriodFields';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { offersAt } from '@/lib/parties';
import { partyHref } from '@/lib/party';
import type { CareRole, PartyRow } from '@/types/view';

/**
 * The form of a new membership between the party the page shows and another one: a person's page
 * asks for the team, and a team's or a unit's for the person.
 */
function MembershipForm({
    uid,
    name,
    person,
    offered,
    onClose,
}: Readonly<{ uid: string; name: string; person: boolean; offered: OfferedRoles; onClose: () => void }>) {
    const t = useViewerMessages().membership;
    const [other, setOther] = useState<PartyRow | null>(null);
    const [role, setRole] = useState<CareRole | null>(null);
    const form = useForm({ other: '', role: '', roleText: '', roleTerminology: '', from: '', until: '' });
    const errors: Partial<Record<string, string>> = form.errors;
    const message = (field: string) => {
        const code = errors[field];
        return code === undefined ? undefined : (t.errors[code] ?? code);
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post(`${partyHref(uid)}/memberships`, { preserveScroll: true, onSuccess: onClose });
    };
    const chosen = other === null ? null : (other.name ?? t.unnamed);
    return (
        <form onSubmit={submit} noValidate className="flex min-w-0 flex-col gap-4">
            <DialogHeader>
                <DialogTitle>{t.add}</DialogTitle>
                <DialogDescription>{fill(person ? t.addToPerson : t.addToTeam, { party: name })}</DialogDescription>
            </DialogHeader>
            <RefusalAlert code={errors.cdr} explain={t.refusals} />
            <FieldGroup>
                <PartyPicker
                    id="membership-other"
                    label={person ? t.team : t.member}
                    placeholder={t.search}
                    error={message('other')}
                    chosen={other}
                    search={(term) => offersAt('/parties/offers', { q: term, sought: person ? 'team' : 'person' })}
                    onChoose={(party) => {
                        setOther(party);
                        form.setData('other', party.uid);
                        form.clearErrors('other');
                    }}
                />
                <CareRoleField
                    offered={offered}
                    chosen={role}
                    label={t.role}
                    none={t.noRole}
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
                <PeriodFields
                    id="membership"
                    from={{ label: t.from, value: form.data.from, error: message('from') }}
                    until={{
                        label: t.until,
                        value: form.data.until,
                        line: t.untilLine,
                        error: message('until'),
                    }}
                    onChange={(days) => {
                        form.setData((data) => ({ ...data, ...days }));
                        form.clearErrors('from', 'until');
                    }}
                />
            </FieldGroup>
            {chosen !== null && form.data.from !== '' ? (
                <MembershipEffect
                    member={person ? name : chosen}
                    team={person ? chosen : name}
                    from={form.data.from}
                    until={form.data.until}
                />
            ) : null}
            <p className="text-muted-foreground text-sm">{t.audited}</p>
            <DialogFooter>
                <Button type="button" variant="outline" onClick={onClose}>
                    {t.cancel}
                </Button>
                <Button type="submit" disabled={form.processing}>
                    {t.addConfirm}
                </Button>
            </DialogFooter>
        </form>
    );
}

/** The dialog that adds a membership to a person, a care team or a unit. */
export function AddMembership({
    open,
    onOpenChange,
    ...form
}: Readonly<{
    uid: string;
    name: string;
    person: boolean;
    offered: OfferedRoles;
    open: boolean;
    onOpenChange: (open: boolean) => void;
}>) {
    return (
        <Dialog open={open} onOpenChange={onOpenChange}>
            <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto">
                {open ? <MembershipForm {...form} onClose={() => onOpenChange(false)} /> : null}
            </DialogContent>
        </Dialog>
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Field,
    FieldDescription,
    FieldError,
    FieldLabel,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@ferrohealth/ui';

import { useViewerMessages } from '@/lang';
import type { CareRole, Failure } from '@/types/view';

/** The care roles the CDR lists, or how their read failed; `null` while they are read. */
export type OfferedRoles = { roles: CareRole[]; failure: Failure | null } | null;

/**
 * The role of a writer that knows no other: the draft access control package, Terminology, names
 * `PART` for it, so it is offered when the CDR lists no role.
 */
const PARTICIPATION: CareRole = { text: 'Participation', code: 'PART', terminology: 'HL7_ParticipationType' };

/** The key a role has in the list: its terminology and its code. */
const keyOf = (role: CareRole) => `${role.terminology}::${role.code}`;

/**
 * The choice of a care role among those the CDR lists. A role that is chosen and not among them, as
 * a stored one can be, is offered first, so it is never replaced for want of a place in the list.
 */
export function CareRoleField({
    offered,
    chosen,
    label,
    none,
    line,
    error,
    onChoose,
}: Readonly<{
    offered: OfferedRoles;
    chosen: CareRole | null;
    /** What the role is called, a care role unless said. */
    label?: string;
    /** The choice of no role, where a role may be left out. */
    none?: string;
    /** What the field says of a stored role it cannot show. */
    line?: string;
    error: string | undefined;
    onChoose: (role: CareRole | null) => void;
}>) {
    const t = useViewerMessages().care;
    const listed = offered === null || offered.roles.length > 0 ? (offered?.roles ?? []) : [PARTICIPATION];
    const known = chosen === null || listed.some((role) => keyOf(role) === keyOf(chosen));
    const roles = known ? listed : [chosen, ...listed];
    const items = [
        ...(none === undefined ? [] : [{ value: '', label: none }]),
        ...roles.map((role) => ({ value: keyOf(role), label: `${role.text} · ${role.code}` })),
    ];
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor="care-role">{label ?? t.role}</FieldLabel>
            <Select
                items={items}
                value={chosen ? keyOf(chosen) : none === undefined ? null : ''}
                onValueChange={(key: string | null) => onChoose(roles.find((role) => keyOf(role) === key) ?? null)}
            >
                <SelectTrigger
                    id="care-role"
                    aria-label={label ?? t.role}
                    className="w-full"
                    disabled={offered === null}
                    aria-invalid={error ? true : undefined}
                >
                    <SelectValue placeholder={offered === null ? t.rolesReading : t.chooseRole} />
                </SelectTrigger>
                <SelectContent>
                    {items.map((item) => (
                        <SelectItem key={item.value} value={item.value}>
                            {item.label}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            {line ? <FieldDescription>{line}</FieldDescription> : null}
            {offered?.failure ? <FieldDescription>{t.rolesUnread}</FieldDescription> : null}
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

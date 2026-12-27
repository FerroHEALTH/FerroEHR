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
import { fill } from '@/lib/format';
import type { CareRole, Failure } from '@/types/view';

/** The care roles the terminology server lists, the value set they are from and how their read failed. */
export type CareRoles = { roles: CareRole[]; set: string | null; failure: Failure | null };

/** The care roles a field offers; `null` while they are read. */
export type OfferedRoles = CareRoles | null;

/**
 * The role of a writer that knows no other: the draft access control package, Terminology, names
 * `PART` for it, so it is offered when the terminology server lists no role.
 */
const PARTICIPATION: CareRole = { text: 'Participation', code: 'PART', terminology: 'HL7_ParticipationType' };

/** The key a role has in the list: its terminology and its code. */
const keyOf = (role: CareRole) => `${role.terminology}::${role.code}`;

/**
 * The choice of a care role among those the server lists. A role that is chosen and not among them, as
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
    const unlisted = offered !== null && offered.roles.length === 0;
    const missing = unlisted && (offered.failure === null || offered.failure.status === 404) ? offered.set : null;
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
                    // NOTE: FerroHEALTH/FerroUI#1060, WCAG 2.2 SC 1.4.3: the kit's dark hover takes the
                    // placeholder under 4.5:1, so the background stays as it is at rest.
                    className="w-full dark:hover:bg-input/30"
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
            {unlisted ? (
                <FieldDescription className="break-words">
                    {missing === null ? t.rolesUnread : fill(t.rolesMissing, { set: missing })}
                </FieldDescription>
            ) : null}
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

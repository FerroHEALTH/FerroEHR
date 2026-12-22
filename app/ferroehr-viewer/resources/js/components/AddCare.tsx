// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
} from '@ferrohealth/ui';
import { useForm } from '@inertiajs/react';
import { PlusIcon, SearchIcon } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { readCareRoles, searchParties, type Sought } from '@/lib/care';
import { recordHref } from '@/lib/ehr';
import { fill } from '@/lib/format';
import type { CareRole, Failure, PartyRow } from '@/types/view';

/**
 * The role of a writer that knows no other: the draft access control package, Terminology, names
 * `PART` for it, so it is offered when the CDR lists no role.
 */
const PARTICIPATION: CareRole = { text: 'Participation', code: 'PART', terminology: 'HL7_ParticipationType' };

/** The key a role has in the list: its terminology and its code. */
const keyOf = (role: CareRole) => `${role.terminology}::${role.code}`;

/** A search over the CDR's parties and the one chosen from what it found. */
function PartyPicker({
    ehrId,
    sought,
    label,
    line,
    placeholder,
    error,
    chosen,
    onChoose,
}: Readonly<{
    ehrId: string;
    sought: Sought;
    label: string;
    line?: string;
    placeholder: string;
    error: string | undefined;
    chosen: PartyRow | null;
    onChoose: (party: PartyRow | null) => void;
}>) {
    const messages = useViewerMessages();
    const t = messages.care;
    const kinds = messages.parties.kinds;
    const [term, setTerm] = useState('');
    const [found, setFound] = useState<{ parties: PartyRow[]; failure: Failure | null } | null>(null);
    const id = `care-${sought}`;
    const search = () => {
        if (term.trim() === '') return;
        onChoose(null);
        void searchParties(ehrId, sought, term.trim()).then(setFound);
    };
    const describe = (party: PartyRow) => {
        const identifier = party.identifier ?? (party.identifierLast ? `•••• ${party.identifierLast}` : null);
        return [party.name ?? t.unnamed, party.kind ? kinds[party.kind] : null, ...party.roles, identifier]
            .filter((part) => part !== null)
            .join(' · ');
    };
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <div className="flex gap-2">
                <Input
                    id={id}
                    type="search"
                    autoComplete="off"
                    placeholder={placeholder}
                    value={term}
                    onChange={(event) => setTerm(event.target.value)}
                    onKeyDown={(event) => {
                        if (event.key === 'Enter') {
                            event.preventDefault();
                            search();
                        }
                    }}
                    aria-invalid={error ? true : undefined}
                />
                <Button type="button" variant="outline" size="icon" aria-label={placeholder} onClick={search}>
                    <SearchIcon aria-hidden="true" />
                </Button>
            </div>
            {chosen ? (
                <p className="text-sm font-medium" role="status">
                    {describe(chosen)}
                </p>
            ) : found?.failure ? (
                <p className="text-muted-foreground text-sm" role="status">
                    {found.failure.status === null
                        ? t.searchFailedPlain
                        : fill(t.searchFailed, { status: found.failure.status })}
                </p>
            ) : found && found.parties.length === 0 ? (
                <p className="text-muted-foreground text-sm" role="status">
                    {t.noMatch}
                </p>
            ) : found ? (
                <ul className="flex flex-col gap-1" aria-label={label}>
                    {found.parties.map((party) => (
                        <li key={party.uid}>
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                className="h-auto w-full justify-start text-left whitespace-normal"
                                onClick={() => onChoose(party)}
                            >
                                {describe(party)}
                            </Button>
                        </li>
                    ))}
                </ul>
            ) : line ? (
                <FieldDescription>{line}</FieldDescription>
            ) : null}
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

/** The sheet's form, new each time the sheet opens. */
function CareForm({
    ehrId,
    today,
    offered,
    onClose,
}: Readonly<{
    ehrId: string;
    today: string;
    /** The roles the CDR lists, `null` while they are read. */
    offered: { roles: CareRole[]; failure: Failure | null } | null;
    onClose: () => void;
}>) {
    const t = useViewerMessages().care;
    const [carer, setCarer] = useState<PartyRow | null>(null);
    const [provider, setProvider] = useState<PartyRow | null>(null);
    const [role, setRole] = useState<CareRole | null>(null);
    const form = useForm({
        carer: '',
        kind: '',
        role: '',
        roleText: '',
        roleTerminology: '',
        provider: '',
        from: today,
        until: '',
    });
    type Fields = typeof form.data;
    const change = (values: Partial<Fields>) => {
        form.setData((data) => ({ ...data, ...values }));
        form.clearErrors(...(Object.keys(values) as (keyof Fields)[]));
    };
    const errors: Partial<Record<string, string>> = form.errors;
    const error = (...fields: string[]) => {
        const code = fields.map((field) => errors[field]).find((found) => found !== undefined);
        return code === undefined ? undefined : (t.errors[code] ?? code);
    };
    const roles = offered === null || offered.roles.length > 0 ? (offered?.roles ?? []) : [PARTICIPATION];
    const items = roles.map((item) => ({ value: keyOf(item), label: `${item.text} · ${item.code}` }));
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post(recordHref(ehrId, 'care'), { preserveScroll: true, onSuccess: onClose });
    };
    const roleError = error('role', 'roleText', 'roleTerminology');
    return (
        <form onSubmit={submit} noValidate className="flex h-full flex-col">
            <SheetHeader>
                <SheetTitle>{t.add}</SheetTitle>
                <SheetDescription>{t.addLine}</SheetDescription>
            </SheetHeader>
            <FieldGroup className="flex-1 overflow-y-auto px-4">
                <RefusalAlert code={errors.cdr} explain={t.refusals} />
                {errors.subject ? <FieldError>{t.noSubject}</FieldError> : null}
                <PartyPicker
                    ehrId={ehrId}
                    sought="carer"
                    label={t.carer}
                    line={t.carerLine}
                    placeholder={t.searchCarer}
                    error={error('carer', 'kind')}
                    chosen={carer}
                    onChoose={(party) => {
                        setCarer(party);
                        change({ carer: party?.uid ?? '', kind: party?.kind ?? '' });
                    }}
                />
                <Field data-invalid={roleError ? true : undefined}>
                    <FieldLabel htmlFor="care-role">{t.role}</FieldLabel>
                    <Select
                        items={items}
                        value={role ? keyOf(role) : null}
                        onValueChange={(key: string | null) => {
                            const chosen = roles.find((candidate) => keyOf(candidate) === key) ?? null;
                            setRole(chosen);
                            change({
                                role: chosen?.code ?? '',
                                roleText: chosen?.text ?? '',
                                roleTerminology: chosen?.terminology ?? '',
                            });
                        }}
                    >
                        <SelectTrigger
                            id="care-role"
                            aria-label={t.role}
                            className="w-full"
                            disabled={offered === null}
                            aria-invalid={roleError ? true : undefined}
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
                    {offered?.failure ? <FieldDescription>{t.rolesUnread}</FieldDescription> : null}
                    {roleError ? <FieldError>{roleError}</FieldError> : null}
                </Field>
                <PartyPicker
                    ehrId={ehrId}
                    sought="provider"
                    label={t.provider}
                    line={t.providerLine}
                    placeholder={t.searchProvider}
                    error={error('provider')}
                    chosen={provider}
                    onChoose={(party) => {
                        setProvider(party);
                        change({ provider: party?.uid ?? '' });
                    }}
                />
                <div className="grid gap-4 sm:grid-cols-2">
                    <Field data-invalid={error('from') ? true : undefined}>
                        <FieldLabel htmlFor="care-from">{t.from}</FieldLabel>
                        <Input
                            id="care-from"
                            type="date"
                            value={form.data.from}
                            onChange={(event) => change({ from: event.target.value })}
                            aria-invalid={error('from') ? true : undefined}
                        />
                        {error('from') ? <FieldError>{error('from')}</FieldError> : null}
                    </Field>
                    <Field data-invalid={error('until') ? true : undefined}>
                        <FieldLabel htmlFor="care-until">{t.until}</FieldLabel>
                        <Input
                            id="care-until"
                            type="date"
                            value={form.data.until}
                            onChange={(event) => change({ until: event.target.value })}
                            aria-invalid={error('until') ? true : undefined}
                        />
                        <FieldDescription>{t.untilLine}</FieldDescription>
                        {error('until') ? <FieldError>{error('until')}</FieldError> : null}
                    </Field>
                </div>
            </FieldGroup>
            <SheetFooter className="flex-row">
                <Button type="submit" disabled={form.processing}>
                    {t.addConfirm}
                </Button>
                <Button type="button" variant="outline" onClick={onClose}>
                    {t.cancel}
                </Button>
            </SheetFooter>
        </form>
    );
}

/**
 * The record header's button that opens the sheet to add a care relationship: a carer found by name
 * or identifier, the care role, the provider and the period. The care roles are read when it opens.
 */
export function AddCare({ ehrId, today }: Readonly<{ ehrId: string; today: string }>) {
    const t = useViewerMessages().care;
    const [open, setOpen] = useState(false);
    const [offered, setOffered] = useState<{ roles: CareRole[]; failure: Failure | null } | null>(null);
    const show = () => {
        setOpen(true);
        if (offered === null || offered.failure) void readCareRoles().then(setOffered);
    };
    return (
        <>
            <Button size="sm" onClick={show}>
                <PlusIcon aria-hidden="true" />
                {t.add}
            </Button>
            <Sheet open={open} onOpenChange={setOpen}>
                <SheetContent size="md">
                    {open ? (
                        <CareForm ehrId={ehrId} today={today} offered={offered} onClose={() => setOpen(false)} />
                    ) : null}
                </SheetContent>
            </Sheet>
        </>
    );
}

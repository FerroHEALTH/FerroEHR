// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    buttonVariants,
    Card,
    CardContent,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    FieldLegend,
    FieldSet,
    Input,
    PageHeader,
    SegmentedChoice,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import type { FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { partyHref } from '@/lib/party';
import type { FrameProps } from '@/types/global';
import type { Part, PartyRow } from '@/types/view';

/** A party's kind. */
type Kind = NonNullable<PartyRow['kind']>;

/** What the form shows of a stored party (`views::party_form::Draft`). */
type Draft = {
    kind: Kind;
    name: string;
    kindText: string | null;
    issuer: string | null;
    identifier: string | null;
    identifierLast: string | null;
    address: string | null;
    partOf: string | null;
    /** The name of that party, which the choices need not hold. */
    partOfName: string | null;
    /** The parts the party holds in a shape the form cannot carry. */
    fixed: ('name' | 'kindText' | 'identifier' | 'address')[];
    version: string;
    next: number | null;
};

/** A party "part of" chooses (`views::party_form::Choice`). */
type Choice = { uid: string; name: string | null; kind: Kind };

/** The form's props (`views::party_form::PartyForm`). */
type Props = {
    form: {
        uid: string | null;
        draft: Part<Draft> | null;
        organisations: Part<Choice[]>;
        persons: Part<Choice[]>;
    };
};

/** Every kind, in the order the form offers them. */
const KINDS: Kind[] = ['PERSON', 'ORGANISATION', 'GROUP', 'ROLE', 'AGENT'];

/** The value of "no party" in the choice of "part of" (`handlers::party_form::NOBODY`). */
const NONE = 'none';

/** The fields of the form. */
function Fields({
    uid,
    draft,
    organisations,
    persons,
}: Readonly<{ uid: string | null; draft: Draft | null; organisations: Choice[]; persons: Choice[] }>) {
    const t = useViewerMessages().partyForm;
    const kinds = useViewerMessages().parties.kinds;
    const form = useForm({
        kind: draft?.kind ?? 'GROUP',
        name: draft?.name ?? '',
        kindText: draft?.kindText ?? '',
        issuer: draft?.issuer ?? '',
        identifier: draft?.identifier ?? '',
        address: draft?.address ?? '',
        partOf: draft?.partOf ?? NONE,
        partOfKind: '',
        version: draft?.version ?? '',
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const role = form.data.kind === 'ROLE';
    const choices = role ? persons : organisations;
    const items = [
        { value: NONE, label: t.none },
        // The choices are the newest parties, so the one the party has need not be among them.
        ...(draft?.partOf && !choices.some((choice) => choice.uid === draft.partOf)
            ? [{ value: draft.partOf, label: draft.partOfName ?? t.unnamed }]
            : []),
        ...choices.map((choice) => ({ value: choice.uid, label: choice.name ?? t.unnamed })),
    ];
    const submit = (event: FormEvent) => {
        event.preventDefault();
        const chosen = choices.find((choice) => choice.uid === form.data.partOf);
        form.transform((data) => ({ ...data, partOfKind: chosen?.kind ?? '' }));
        if (uid) form.put(partyHref(uid));
        else form.post('/parties/new');
    };
    // The issuer is a part of the identifier.
    const isFixed = (id: string) => (draft?.fixed ?? []).some((part) => part === (id === 'issuer' ? 'identifier' : id));
    const field = (
        id: 'name' | 'kindText' | 'issuer' | 'identifier' | 'address',
        label: string,
        placeholder: string,
        mono = false,
    ) => (
        <Field data-invalid={errors[id] ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <Input
                id={id}
                className={mono ? 'font-mono' : undefined}
                autoComplete="off"
                placeholder={placeholder}
                disabled={isFixed(id)}
                aria-describedby={isFixed(id) ? `${id}-fixed` : undefined}
                aria-invalid={errors[id] ? true : undefined}
                value={form.data[id]}
                onChange={(event) => form.setData(id, event.target.value)}
            />
            {isFixed(id) ? <FieldDescription id={`${id}-fixed`}>{t.fixed}</FieldDescription> : null}
            {errors[id] ? <FieldError>{t.errors[errors[id]] ?? errors[id]}</FieldError> : null}
        </Field>
    );
    return (
        <form onSubmit={submit} noValidate>
            <FieldGroup>
                <RefusalAlert code={errors.cdr} />
                {errors.version ? <FieldError>{t.errors[errors.version]}</FieldError> : null}
                {uid ? (
                    <Field className="sm:max-w-[calc(50%-0.5rem)]">
                        <FieldLabel htmlFor="kind">{t.kind}</FieldLabel>
                        <Input id="kind" disabled value={kinds[form.data.kind] ?? form.data.kind} />
                    </Field>
                ) : (
                    <FieldSet data-invalid={errors.kind ? true : undefined} className="min-w-0 items-start">
                        <FieldLegend variant="label">{t.kind}</FieldLegend>
                        <div className="max-w-full overflow-x-auto">
                            <SegmentedChoice
                                label={t.kind}
                                name="kind"
                                choices={KINDS.map((kind) => ({ value: kind, label: kinds[kind] ?? kind }))}
                                value={form.data.kind}
                                onChange={(kind) => form.setData({ ...form.data, kind: kind as Kind, partOf: NONE })}
                            />
                        </div>
                        {errors.kind ? <FieldError>{t.errors.kind}</FieldError> : null}
                    </FieldSet>
                )}
                <div className="grid gap-x-4 gap-y-7 sm:grid-cols-2">
                    {field('name', t.name, t.namePlaceholder)}
                    {field('kindText', t.type, t.typePlaceholder)}
                </div>
                <div className="grid gap-x-4 gap-y-7 sm:grid-cols-2">
                    {field('issuer', t.issuer, t.issuerPlaceholder, true)}
                    <div className="flex flex-col gap-2">
                        {field(
                            'identifier',
                            t.identifier,
                            draft?.identifierLast ? `•••• ${draft.identifierLast}` : t.identifierPlaceholder,
                            true,
                        )}
                        {draft?.identifierLast ? <FieldDescription>{t.identifierKept}</FieldDescription> : null}
                    </div>
                </div>
                {field('address', t.address, t.addressPlaceholder)}
                <Field data-invalid={errors.partOf ? true : undefined}>
                    <FieldLabel htmlFor="part-of">{role ? t.performer : t.partOf}</FieldLabel>
                    <Select
                        items={items}
                        value={form.data.partOf}
                        onValueChange={(value) => form.setData('partOf', value ?? form.data.partOf)}
                    >
                        <SelectTrigger id="part-of" className="w-full">
                            <SelectValue />
                        </SelectTrigger>
                        <SelectContent>
                            {items.map((item) => (
                                <SelectItem key={item.value} value={item.value}>
                                    {item.label}
                                </SelectItem>
                            ))}
                        </SelectContent>
                    </Select>
                    {errors.partOf ? <FieldError>{t.errors[errors.partOf]}</FieldError> : null}
                </Field>
                <Field orientation="horizontal">
                    <Button type="submit" disabled={form.processing}>
                        {uid ? fill(t.save, { version: draft?.next ?? '' }) : t.create}
                    </Button>
                    <Link href={uid ? partyHref(uid) : '/parties'} className={buttonVariants({ variant: 'outline' })}>
                        {t.cancel}
                    </Link>
                </Field>
            </FieldGroup>
        </form>
    );
}

/** A new party, or the next version of a stored one. */
export default function PartyForm({ form }: Readonly<Props>) {
    const t = useViewerMessages().partyForm;
    const draft = form.draft?.state === 'read' ? form.draft.value : null;
    const title = form.uid ? fill(t.editTitle, { name: draft?.name ?? '' }) : t.title;
    const line = form.uid ? fill(t.editLine, { version: draft?.next ?? '' }) : t.line;
    const failure =
        form.draft?.state === 'failed'
            ? form.draft.failure
            : form.organisations.state === 'failed'
              ? form.organisations.failure
              : form.persons.state === 'failed'
                ? form.persons.failure
                : null;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={title} description={line} />
                {failure ? <FailureNote failure={failure} /> : null}
                {form.draft?.state === 'failed' ? null : (
                    <Card className="max-w-3xl">
                        <CardContent>
                            <Fields
                                uid={form.uid}
                                draft={draft}
                                organisations={form.organisations.state === 'read' ? form.organisations.value : []}
                                persons={form.persons.state === 'read' ? form.persons.value : []}
                            />
                        </CardContent>
                    </Card>
                )}
            </div>
        </>
    );
}

PartyForm.layout = (props: Props): FrameProps => {
    const draft = props.form.draft?.state === 'read' ? props.form.draft.value : null;
    return {
        crumbs: props.form.uid
            ? [
                  { nav: 'parties', href: '/parties' },
                  draft?.name ? { title: draft.name, href: partyHref(props.form.uid) } : { nav: 'party' },
                  { nav: 'editParty' },
              ]
            : [{ nav: 'parties', href: '/parties' }, { nav: 'newParty' }],
    };
};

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
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { useState, type FormEvent } from 'react';

import { CodeSelect } from '@/components/CodeSelect';
import { FailureNote } from '@/components/FailureNote';
import { PartyPicker } from '@/components/PartyPicker';
import { RefusalAlert } from '@/components/RefusalAlert';
import { StateField } from '@/components/StateField';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import { keptStateOf } from '@/lib/lifecycle';
import { offersAt } from '@/lib/parties';
import { partyHref } from '@/lib/party';
import type { FrameProps } from '@/types/global';
import type { LifecycleStates, Part, PartyRow } from '@/types/view';

/** A party's kind. */
type Kind = NonNullable<PartyRow['kind']>;

/** A coded value of the stored party its template does not allow (`views::party_refused::RefusedPart`). */
type RefusedPart = {
    /** The JSON pointer of its element in the stored version. */
    key: string;
    /** The names of the nodes it stands in and its own. */
    names: string[];
    held: string;
    offers: { value: string; label: string }[];
    clearable: boolean;
};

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
    /** The name of that party. */
    partOfName: string | null;
    /** The parts the party holds in a shape the form cannot carry. */
    fixed: ('name' | 'kindText' | 'identifier' | 'address')[];
    /** The coded values its template does not allow. */
    refused: RefusedPart[];
    version: string;
    next: number | null;
};

/** The form's props (`views::party_form::PartyForm`). */
type Props = {
    form: {
        uid: string | null;
        draft: Part<Draft> | null;
        states: Part<LifecycleStates> | null;
    };
};

/** Every kind, in the order the form offers them. */
const KINDS: Kind[] = ['PERSON', 'ORGANISATION', 'GROUP', 'ROLE', 'AGENT'];

/** The value of "no party" in the choice of "part of" (`handlers::party_form::NOBODY`). */
const NONE = 'none';

/** The choice of a refused part that leaves its stored value, and the one that leaves the part out. */
const KEEP = 'keep';
const CLEAR = 'clear';

/** The prefix of a choice that names a code, which keeps it apart from the two above. */
const CODE = 'code:';

/** What the form posts for the refused parts, from the choice of each. */
function repairsOf(choices: Record<string, string>): { replaced: Record<string, string>; cleared: string[] } {
    const made = Object.entries(choices);
    return {
        replaced: Object.fromEntries(
            made
                .filter(([, choice]) => choice.startsWith(CODE))
                .map(([key, choice]) => [key, choice.slice(CODE.length)]),
        ),
        cleared: made.filter(([, choice]) => choice === CLEAR).map(([key]) => key),
    };
}

/** The stored values the template does not allow, each kept until the person picks another one or none. */
function RefusedParts({
    parts,
    choices,
    errors,
    onChoose,
}: Readonly<{
    parts: RefusedPart[];
    choices: Record<string, string>;
    errors: Partial<Record<string, string>>;
    onChoose: (key: string, choice: string) => void;
}>) {
    const t = useViewerMessages().partyForm;
    if (parts.length === 0) return null;
    return (
        <FieldSet className="min-w-0">
            <FieldLegend>{t.refusedParts}</FieldLegend>
            <FieldDescription>{t.refusedPartsLine}</FieldDescription>
            {parts.map((part) => {
                const words = Object.fromEntries([
                    [KEEP, fill(t.keepValue, { value: part.held })],
                    ...part.offers.map((offer) => [CODE + offer.value, offer.label] as const),
                    [CLEAR, t.clearValue],
                ]) as Record<string, string>;
                return (
                    <CodeSelect
                        key={part.key}
                        id={`refused-${part.key}`}
                        label={part.names.join(' › ')}
                        description={part.offers.length === 0 && !part.clearable ? t.noOffer : undefined}
                        codes={[
                            KEEP,
                            ...part.offers.map((offer) => CODE + offer.value),
                            ...(part.clearable ? [CLEAR] : []),
                        ]}
                        words={words}
                        value={choices[part.key] ?? KEEP}
                        error={errors[`refused.${part.key}`] ? t.errors.refusedPart : undefined}
                        onChange={(choice) => onChoose(part.key, choice)}
                    />
                );
            })}
        </FieldSet>
    );
}

/** The fields of the form. */
function Fields({
    uid,
    draft,
    states,
}: Readonly<{ uid: string | null; draft: Draft | null; states: Props['form']['states'] }>) {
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
        lifecycle: keptStateOf(states),
    });
    const errors: Partial<Record<string, string>> = form.errors;
    const role = form.data.kind === 'ROLE';
    // The party chosen: one a search found, the one the stored party has by its name, or none.
    const [chosen, setChosen] = useState<PartyRow | string | null>(
        draft?.partOf ? (draft.partOfName ?? t.unnamed) : null,
    );
    const choose = (party: PartyRow | null) => {
        setChosen(party);
        form.setData((data) => ({ ...data, partOf: party?.uid ?? NONE, partOfKind: party?.kind ?? '' }));
    };
    const [choices, setChoices] = useState<Record<string, string>>({});
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ ...data, ...repairsOf(choices) }));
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
                {errors.places ? (
                    <div className="flex flex-col gap-1">
                        <FieldError>{t.places}</FieldError>
                        <ul className="list-disc pl-5 text-sm break-words">
                            {errors.places.split('\n').map((place) => (
                                <li key={place}>{place}</li>
                            ))}
                        </ul>
                    </div>
                ) : null}
                <RefusedParts
                    parts={draft?.refused ?? []}
                    choices={choices}
                    errors={errors}
                    onChoose={(key, choice) => setChoices((made) => ({ ...made, [key]: choice }))}
                />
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
                                onChange={(kind) => {
                                    setChosen(null);
                                    form.setData({ ...form.data, kind: kind as Kind, partOf: NONE, partOfKind: '' });
                                }}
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
                <PartyPicker
                    key={role ? 'performer' : 'part-of'}
                    id="part-of"
                    label={role ? t.performer : t.partOf}
                    placeholder={role ? t.searchPerformer : t.searchPartOf}
                    error={errors.partOf ? t.errors[errors.partOf] : undefined}
                    chosen={chosen}
                    search={(term) => offersAt('/parties/offers', { q: term, sought: role ? 'actor' : 'organisation' })}
                    onChoose={choose}
                    onClear={role ? undefined : () => choose(null)}
                />
                <StateField
                    states={states}
                    value={form.data.lifecycle}
                    error={errors.lifecycle}
                    onChange={(lifecycle) => form.setData('lifecycle', lifecycle)}
                />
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
    const failure = form.draft?.state === 'failed' ? form.draft.failure : null;
    return (
        <>
            <Head title={title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={title} description={line} />
                {failure ? <FailureNote failure={failure} /> : null}
                {form.draft?.state === 'failed' ? null : (
                    <Card className="max-w-3xl">
                        <CardContent>
                            <Fields uid={form.uid} draft={draft} states={form.states} />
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

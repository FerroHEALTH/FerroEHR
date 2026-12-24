// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Badge,
    Button,
    buttonVariants,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Dialog,
    DialogContent,
    DialogDescription,
    DialogFooter,
    DialogHeader,
    DialogTitle,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    PageHeader,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    Switch,
    SwitchField,
    Table,
    TableBody,
    TableCell,
    TableHead,
    useLocale,
} from '@ferrohealth/ui';
import { Head, Link, useForm } from '@inertiajs/react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { DirectiveLines, RuleText, Scopes } from '@/components/DirectiveLines';
import { FailureNote } from '@/components/FailureNote';
import { FoldedHeader, FoldedRow } from '@/components/FoldedRow';
import { AddClassification, AddDirective, AddJustification, AddRestriction, CodeSet } from '@/components/PolicyAdd';
import { PolicyChanges } from '@/components/PolicyChanges';
import { UndrawnMembers } from '@/components/PolicyMembers';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { openDirective, useDirectiveWords } from '@/lib/access';
import { fill, period } from '@/lib/format';
import {
    formOf,
    POLICY,
    type DirectiveRow,
    type Policy,
    type PolicyChange,
    type PolicyChoices,
    type PolicyForm,
} from '@/lib/policy';
import type { FrameProps } from '@/types/global';
import type { AccessDirective, Part } from '@/types/view';

/** The page's props (`handlers::access_policy_edit::form`). */
type Props = { policy: Part<Policy | null>; review: PolicyChange[] | null; choices: PolicyChoices };

/** The members of the form that are lists of rows. */
type ListKey = 'justifications' | 'classifications' | 'rules' | 'catalogue' | 'restrictions';

/** The cell of a row's name field, which a phone lets shrink beside the row's controls. */
const NAMED = 'min-w-32 sm:min-w-48';

/** The units a period is written in, by their ISO 8601 letter. */
type Unit = 'D' | 'W' | 'M' | 'Y';

/**
 * A period as a whole number of one unit, posted as an ISO 8601 duration; empty for none. A stored
 * period of several units is named and stays until another is entered.
 */
function PeriodField({
    id,
    label,
    line,
    units,
    value,
    error,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    line: string;
    units: Unit[];
    value: string;
    error: string | undefined;
    onChange: (value: string) => void;
}>) {
    const t = useViewerMessages().policyEdit;
    const locale = useLocale();
    const parts = /^P(\d*)([YMWD])$/.exec(value);
    const [unit, setUnit] = useState<Unit>((parts?.[2] as Unit | undefined) ?? units[0] ?? 'D');
    const amount = parts?.[1] ?? '';
    const write = (next: string, of: Unit) => onChange(next === '' ? '' : `P${next}${of}`);
    const items = units.map((letter) => ({ value: letter, label: t.units[letter] }));
    return (
        <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor={id}>{label}</FieldLabel>
            <div className="flex max-w-xs gap-2">
                <Input
                    id={id}
                    autoComplete="off"
                    inputMode="numeric"
                    aria-invalid={error ? true : undefined}
                    value={amount}
                    onChange={(event) => write(event.target.value.replace(/\D/g, ''), unit)}
                />
                <Select
                    items={items}
                    value={unit}
                    onValueChange={(next) => {
                        const picked = units.find((letter) => letter === next);
                        if (picked === undefined) return;
                        setUnit(picked);
                        if (amount !== '') write(amount, picked);
                    }}
                >
                    <SelectTrigger aria-label={fill(t.unitOf, { label })} className="w-32 shrink-0">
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
            </div>
            <FieldDescription>
                {value !== '' && parts === null ? fill(t.staysAt, { period: period(locale, value) }) : line}
            </FieldDescription>
            {error ? <FieldError>{error}</FieldError> : null}
        </Field>
    );
}

/** A card of rows with the button that adds one. */
function Rows({
    title,
    line,
    empty,
    heads,
    stays = [],
    error,
    add,
    onAdd,
    footer,
    children,
}: Readonly<{
    title: string;
    line: string;
    empty: string | null;
    heads: readonly string[];
    /** The heads of the columns that hold a control, which a phone keeps. */
    stays?: readonly string[];
    error: boolean;
    add: string;
    onAdd: () => void;
    footer?: ReactNode;
    children: ReactNode;
}>) {
    const t = useViewerMessages().policyEdit;
    return (
        <Card>
            <CardHeader>
                <CardTitle>{title}</CardTitle>
                <CardDescription>{line}</CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                {empty === null ? (
                    <Table>
                        <FoldedHeader name={heads[0] ?? ''} folded={heads.slice(1)}>
                            {stays.map((head) => (
                                <TableHead key={head}>{head}</TableHead>
                            ))}
                            <TableHead>
                                <span className="sr-only">{t.remove}</span>
                            </TableHead>
                        </FoldedHeader>
                        <TableBody>{children}</TableBody>
                    </Table>
                ) : (
                    <p className="text-muted-foreground text-sm">{empty}</p>
                )}
                {error ? <FieldError>{t.rowError}</FieldError> : null}
                <div>
                    <Button type="button" variant="outline" onClick={onAdd}>
                        {add}
                    </Button>
                </div>
                {footer}
            </CardContent>
        </Card>
    );
}

/** The form over `policy`, its members and the review of what they change. */
function EditForm({
    policy,
    review,
    choices,
}: Readonly<{ policy: Policy; review: PolicyChange[] | null; choices: PolicyChoices }>) {
    const t = useViewerMessages().policyEdit;
    const p = useViewerMessages().accessPolicy;
    const rule = useViewerMessages().access.rule;
    const said = useDirectiveWords();
    // The rows name stored items by place, so they stay beside the version the form was drawn from.
    const [stored] = useState(policy);
    const [adding, setAdding] = useState<ListKey | null>(null);
    const [reviewing, setReviewing] = useState(false);
    const form = useForm<PolicyForm>(formOf(stored));
    const errors: Partial<Record<string, string>> = form.errors;
    const { data } = form;
    const next = (stored.number ?? 0) + 1;

    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post(`${POLICY}/edit`, { preserveScroll: true, onSuccess: () => setReviewing(true) });
    };
    const commit = () => form.put(POLICY, { onError: () => setReviewing(false) });

    const remove = (list: ListKey, at: number, name: string) => (
        <TableCell className="text-right">
            <Button
                type="button"
                variant="ghost"
                size="sm"
                aria-label={fill(t.removeOf, { name })}
                onClick={() =>
                    form.setData((held) => ({ ...held, [list]: held[list].filter((_, index) => index !== at) }))
                }
            >
                {t.remove}
            </Button>
        </TableCell>
    );
    const nameField = (
        list: Exclude<ListKey, 'justifications'>,
        at: number,
        row: Readonly<{ name: string }>,
        label: string,
    ) => (
        <Input
            aria-label={fill(t.nameOf, { list: label, number: at + 1 })}
            autoComplete="off"
            value={row.name}
            onChange={(event) => {
                const name = event.target.value;
                form.setData((held) => ({
                    ...held,
                    [list]: held[list].map((current, index) => (index === at ? { ...current, name } : current)),
                }));
            }}
        />
    );
    const adder = (list: ListKey) => ({
        choices,
        open: adding === list,
        onOpenChange: (open: boolean) => setAdding(open ? list : null),
    });
    const words = (codes: string[], known: Record<string, string>) =>
        codes.map((code) => known[code] ?? code).join(', ');

    const directives = (list: 'rules' | 'catalogue', kept: AccessDirective[], label: string) =>
        data[list].map((row, at) => {
            const held = row.kept === undefined ? undefined : kept[row.kept];
            const directive = held ?? {
                ...openDirective,
                names:
                    row.caller === '' ? [] : [[{ kind: 'caller_kind', values: [words([row.caller], t.callerWords)] }]],
                operations: row.operations,
                covers: row.archetype === '' ? [] : [[{ kind: 'archetypes', values: [row.archetype] }]],
            };
            return (
                <FoldedRow
                    key={row.kept === undefined ? `new-${at}` : `kept-${row.kept}`}
                    className={NAMED}
                    name={nameField(list, at, row, label)}
                    values={[
                        ...(list === 'catalogue' ? [{ label: p.kind, value: said.kind(held?.kind ?? row.kind) }] : []),
                        { label: p.effect, value: said.effect(held?.effect ?? row.effect) },
                        { label: rule, value: <DirectiveLines directive={directive} /> },
                    ]}
                >
                    <TableCell>
                        <Switch
                            aria-label={fill(t.emergencyOf, { name: row.name })}
                            checked={row.emergency}
                            onCheckedChange={(emergency) =>
                                form.setData((all) => ({
                                    ...all,
                                    [list]: all[list].map((current: DirectiveRow, index) =>
                                        index === at ? { ...current, emergency } : current,
                                    ),
                                }))
                            }
                        />
                    </TableCell>
                    {remove(list, at, row.name)}
                </FoldedRow>
            );
        });

    return (
        <>
            <form onSubmit={submit} noValidate className="flex flex-col gap-6">
                <RefusalAlert code={errors.cdr} explain={t.refusals} />
                {errors.version ? (
                    <FieldError>
                        {t.stale}{' '}
                        <a href={`${POLICY}/edit`} className="underline">
                            {t.reload}
                        </a>
                    </FieldError>
                ) : null}
                {errors.changes ? <FieldError>{t.unchanged}</FieldError> : null}
                <Card>
                    <CardHeader>
                        <CardTitle>{t.careTitle}</CardTitle>
                        <CardDescription>{t.careLine}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        <FieldGroup>
                            <SwitchField
                                name="care-required"
                                label={t.careRequired}
                                description={t.careRequiredLine}
                                checked={data.careRequired}
                                onChange={(checked) => form.setData('careRequired', checked)}
                            />
                            <PeriodField
                                id="grace"
                                label={t.grace}
                                line={t.graceLine}
                                units={['D', 'W', 'M', 'Y']}
                                value={data.grace}
                                error={errors.grace ? t.periodError : undefined}
                                onChange={(value) => form.setData('grace', value)}
                            />
                            <PeriodField
                                id="self-declared"
                                label={t.selfDeclared}
                                line={t.selfDeclaredLine}
                                units={['D', 'W', 'M', 'Y']}
                                value={data.selfDeclared}
                                error={errors.selfDeclared ? t.periodError : undefined}
                                onChange={(value) => form.setData('selfDeclared', value)}
                            />
                            <SwitchField
                                name="purpose-required"
                                label={t.purposeRequired}
                                description={t.purposeRequiredLine}
                                checked={data.purposeRequired}
                                onChange={(checked) => form.setData('purposeRequired', checked)}
                            />
                        </FieldGroup>
                    </CardContent>
                </Card>
                <Rows
                    title={t.groundsTitle}
                    line={t.groundsLine}
                    empty={data.justifications.length === 0 ? t.noGrounds : null}
                    heads={[p.ground, p.who, p.purposes]}
                    error={errors.justifications !== undefined}
                    add={t.addGround}
                    onAdd={() => setAdding('justifications')}
                >
                    {data.justifications.map((row, at) => {
                        const held = row.kept === undefined ? undefined : stored.grounds[row.kept];
                        const purposes = held ? held.purposes.join(', ') : words(row.purposes, t.purposeWords);
                        return (
                            <FoldedRow
                                key={row.kept === undefined ? `new-${at}` : `kept-${row.kept}`}
                                name={
                                    <span className="flex items-center gap-2">
                                        {(held ?? row).emergency ? p.emergency : p.justified}
                                        {(held ?? row).emergency ? (
                                            <Badge variant="outline">{p.overrides}</Badge>
                                        ) : null}
                                    </span>
                                }
                                values={[
                                    {
                                        label: p.who,
                                        value: <Scopes scopes={held?.names ?? []} every={t.everyProfessional} />,
                                    },
                                    { label: p.purposes, value: purposes },
                                ]}
                            >
                                {remove('justifications', at, purposes)}
                            </FoldedRow>
                        );
                    })}
                </Rows>
                <Rows
                    title={p.classificationsTitle}
                    line={p.classificationsLine}
                    empty={data.classifications.length === 0 ? p.noClassifications : null}
                    heads={[p.classification, p.data, p.labels]}
                    error={errors.classifications !== undefined}
                    add={t.addClassification}
                    onAdd={() => setAdding('classifications')}
                    footer={
                        <CodeSet
                            name="concealed"
                            legend={t.concealed}
                            line={t.concealedLine}
                            codes={['R', 'V']}
                            words={t.levelWords}
                            chosen={data.concealed}
                            onChange={(concealed) => form.setData('concealed', concealed)}
                        />
                    }
                >
                    {data.classifications.map((row, at) => {
                        const held = row.kept === undefined ? undefined : stored.classifications[row.kept];
                        return (
                            <FoldedRow
                                key={row.kept === undefined ? `new-${at}` : `kept-${row.kept}`}
                                className={NAMED}
                                name={nameField('classifications', at, row, p.classification)}
                                values={[
                                    {
                                        label: p.data,
                                        value: <RuleText text={held ? said.scope(held.data) : row.archetype} />,
                                    },
                                    {
                                        label: p.labels,
                                        value: held ? held.labels.join(', ') : words([row.level], t.levelWords),
                                    },
                                ]}
                            >
                                {remove('classifications', at, row.name)}
                            </FoldedRow>
                        );
                    })}
                </Rows>
                <Rows
                    title={p.rulesTitle}
                    line={p.rulesLine}
                    empty={data.rules.length === 0 ? p.noRules : null}
                    heads={[p.directive, p.effect, rule]}
                    stays={[p.emergencyOverride]}
                    error={errors.rules !== undefined}
                    add={t.addRule}
                    onAdd={() => setAdding('rules')}
                >
                    {directives('rules', stored.rules, p.rulesTitle)}
                </Rows>
                <Rows
                    title={p.catalogueTitle}
                    line={p.catalogueLine}
                    empty={data.catalogue.length === 0 ? p.noCatalogue : null}
                    heads={[p.directive, p.kind, p.effect, rule]}
                    stays={[p.emergencyOverride]}
                    error={errors.catalogue !== undefined}
                    add={t.addCatalogue}
                    onAdd={() => setAdding('catalogue')}
                >
                    {directives('catalogue', stored.catalogue, p.catalogueTitle)}
                </Rows>
                <Rows
                    title={p.logTitle}
                    line={p.logLine}
                    empty={data.restrictions.length === 0 ? p.noRestrictions : null}
                    heads={[p.restriction, p.accessors, p.withheld, p.legalGround]}
                    error={errors.restrictions !== undefined}
                    add={t.addRestriction}
                    onAdd={() => setAdding('restrictions')}
                    footer={
                        <FieldGroup>
                            <PeriodField
                                id="log-period"
                                label={t.logPeriod}
                                line={t.logPeriodLine}
                                units={['Y', 'D']}
                                value={data.logPeriod}
                                error={errors.logPeriod ? t.periodError : undefined}
                                onChange={(value) => form.setData('logPeriod', value)}
                            />
                            <SwitchField
                                name="in-union"
                                label={t.inUnion}
                                description={t.inUnionLine}
                                checked={data.inUnion}
                                onChange={(checked) => form.setData('inUnion', checked)}
                            />
                        </FieldGroup>
                    }
                >
                    {data.restrictions.map((row, at) => {
                        const held = row.kept === undefined ? undefined : stored.logRestrictions[row.kept];
                        return (
                            <FoldedRow
                                key={row.kept === undefined ? `new-${at}` : `kept-${row.kept}`}
                                className={NAMED}
                                name={nameField('restrictions', at, row, p.logTitle)}
                                values={[
                                    {
                                        label: p.accessors,
                                        value: held ? held.accessors.join(', ') : words(row.accessors, t.accessorWords),
                                    },
                                    {
                                        label: p.withheld,
                                        value: held ? held.withheld.join(', ') : words(row.withheld, t.withheldWords),
                                    },
                                    { label: p.legalGround, value: held ? held.grounds.join(', ') : row.ground },
                                ]}
                            >
                                {remove('restrictions', at, row.name)}
                            </FoldedRow>
                        );
                    })}
                </Rows>
                <div className="flex flex-wrap gap-2">
                    <Button type="submit" disabled={form.processing}>
                        {t.review}
                    </Button>
                    <Link href={POLICY} className={buttonVariants({ variant: 'outline' })}>
                        {t.cancel}
                    </Link>
                </div>
            </form>
            <AddJustification
                {...adder('justifications')}
                onAdd={(row) => form.setData('justifications', [...data.justifications, row])}
            />
            <AddClassification
                {...adder('classifications')}
                onAdd={(row) => form.setData('classifications', [...data.classifications, row])}
            />
            <AddDirective
                {...adder('rules')}
                accepted={false}
                onAdd={(row) => form.setData('rules', [...data.rules, row])}
            />
            <AddDirective
                {...adder('catalogue')}
                accepted
                onAdd={(row) => form.setData('catalogue', [...data.catalogue, row])}
            />
            <AddRestriction
                {...adder('restrictions')}
                onAdd={(row) => form.setData('restrictions', [...data.restrictions, row])}
            />
            <Dialog open={reviewing && review !== null} onOpenChange={setReviewing}>
                <DialogContent className="sm:max-w-2xl">
                    <DialogHeader>
                        <DialogTitle>{fill(t.reviewTitle, { number: next })}</DialogTitle>
                        <DialogDescription>{t.reviewLine}</DialogDescription>
                    </DialogHeader>
                    <div className="max-h-[60vh] overflow-y-auto" tabIndex={0} role="group" aria-label={t.changes}>
                        {review === null || review.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.unchanged}</p>
                        ) : (
                            <PolicyChanges changes={review} />
                        )}
                    </div>
                    <DialogFooter>
                        <Button type="button" variant="outline" onClick={() => setReviewing(false)}>
                            {t.back}
                        </Button>
                        <Button
                            type="button"
                            disabled={form.processing || review === null || review.length === 0}
                            onClick={commit}
                        >
                            {fill(t.commit, { number: next })}
                        </Button>
                    </DialogFooter>
                </DialogContent>
            </Dialog>
        </>
    );
}

/** The form that changes the access policy, with the change shown before it is committed. */
export default function PolicyEdit({ policy, review, choices }: Readonly<Props>) {
    const t = useViewerMessages().policyEdit;
    const p = useViewerMessages().accessPolicy;
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader title={t.title} description={t.line} />
                {policy.state === 'failed' ? (
                    <FailureNote failure={policy.failure} />
                ) : policy.value === null ? (
                    <p className="text-muted-foreground text-sm">{p.none}</p>
                ) : (
                    <>
                        <EditForm policy={policy.value} review={review} choices={choices} />
                        <UndrawnMembers members={policy.value.undrawn} />
                    </>
                )}
            </div>
        </>
    );
}

PolicyEdit.layout = (): FrameProps => ({
    crumbs: [{ nav: 'accessPolicy' }, { nav: 'policy', href: POLICY }, { nav: 'policyEdit' }],
});

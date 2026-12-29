// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    CopyButton,
    Field,
    FieldContent,
    FieldDescription,
    FieldGroup,
    FieldLabel,
    FieldLegend,
    FieldSet,
    Input,
    LoggedNote,
    PageHeader,
    RadioGroup,
    RadioGroupItem,
    Select,
    SelectContent,
    SelectItem,
    SelectTrigger,
    SelectValue,
    SegmentedChoice,
    useFormat,
    useLocale,
} from '@ferrohealth/ui';
import { Head, router, useForm } from '@inertiajs/react';
import { CodeIcon, PlayIcon, PlusIcon, SaveIcon, XIcon } from 'lucide-react';
import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from 'react';

import { AqlStatus } from '@/components/AqlStatus';
import { AqlText } from '@/components/AqlText';
import { FailureNote } from '@/components/FailureNote';
import { QueryResult } from '@/components/QueryResult';
import { SaveQueryDialog } from '@/components/SaveQueryDialog';
import { useViewerMessages } from '@/lang';
import { checkAql } from '@/lib/aql';
import {
    canBeBound,
    blankOn,
    compose,
    handedOver,
    handOver,
    isYesNo,
    lacks,
    needsUnit,
    operatorsOf,
    taken,
    unfinished,
    type Composed,
    type Condition,
    type Group,
    type Operator,
    type Order,
    type Shape,
    type Spec,
} from '@/lib/build';
import { counted, fill } from '@/lib/format';
import { useRan } from '@/lib/use-ran';
import type { FrameProps } from '@/types/global';
import type { AqlChecked, BuildPoint, Built, NamedPatient, Part, StoredRan } from '@/types/view';

/** A template the builder can start from (`views::build::Template`). */
type BuildTemplate = { id: string; concept: string };

/** The page's props (`handlers::build::show` and `handlers::build::run`). */
type Props = {
    templates: Part<BuildTemplate[]>;
    template: string | null;
    built: Part<Built> | null;
    run: Part<StoredRan> | null;
    patients: Part<NamedPatient[]> | null;
};

/** The pause after the last change before the written AQL is checked again. */
const SETTLE_MS = 300;

/** The shapes a query returns, in the order the form offers them. */
const SHAPES: Shape[] = ['points', 'compositions', 'count', 'ehrs'];

/** The form a template starts with: its first data point, no condition, the newest 100. */
function started(built: Built | null): Spec {
    const first = built?.points[0];
    return {
        shape: 'points',
        points: first ? [first.key] : [],
        conditions: [],
        all: true,
        groups: [],
        everyone: false,
        order: 'newest',
        limit: '100',
    };
}

/** A data point as the form names it: its name and where it lies, the document itself for one outside an entry. */
function useNamed(): (point: BuildPoint) => string {
    const t = useViewerMessages().build;
    return ({ key, label, place, root }) =>
        [key === '/category' ? t.category : label, place, root.key === '' ? t.document : '']
            .filter(Boolean)
            .join(' · ');
}

/** A data point by its key, offered from `points`. */
function PointSelect({
    id,
    label,
    points,
    value,
    onChange,
}: Readonly<{
    id: string;
    label: string;
    points: readonly BuildPoint[];
    value: string;
    onChange: (key: string) => void;
}>) {
    const named = useNamed();
    return (
        <Select
            items={points.map((point) => ({ value: point.key, label: named(point) }))}
            value={value}
            onValueChange={(picked) => onChange(String(picked))}
        >
            <SelectTrigger id={id} aria-label={label} className="w-full min-w-0 flex-1">
                <SelectValue className="truncate" />
            </SelectTrigger>
            <SelectContent>
                {points.map((point) => (
                    <SelectItem key={point.key} value={point.key}>
                        {named(point)}
                    </SelectItem>
                ))}
            </SelectContent>
        </Select>
    );
}

/** One condition: its data point, its comparison, its value and, for a quantity of more than one unit, its unit. */
function ConditionRow({
    id,
    condition,
    points,
    onChange,
    onRemove,
}: Readonly<{
    id: string;
    condition: Condition;
    points: readonly BuildPoint[];
    onChange: (condition: Condition) => void;
    onRemove: () => void;
}>) {
    const t = useViewerMessages().build;
    const { yes, no } = useViewerMessages().values;
    const point = points.find((candidate) => candidate.key === condition.key);
    const units = point?.rmType === 'DV_QUANTITY' ? point.units : [];
    const missing = lacks(condition, point);
    const choices = isYesNo(point)
        ? [
              { code: 'true', label: yes },
              { code: 'false', label: no },
          ]
        : (point?.choices ?? []);
    return (
        <div className="flex flex-wrap items-center gap-2">
            <div className="w-full min-w-0">
                <PointSelect
                    id={`${id}-point`}
                    label={t.point}
                    points={points}
                    value={condition.key}
                    onChange={(key) => {
                        const picked = points.find((candidate) => candidate.key === key);
                        if (picked) onChange(blankOn(picked));
                    }}
                />
            </div>
            <Select value={condition.op} onValueChange={(picked) => onChange({ ...condition, op: picked as Operator })}>
                <SelectTrigger aria-label={t.operator} className="w-20 font-mono">
                    <SelectValue />
                </SelectTrigger>
                <SelectContent>
                    {operatorsOf(point).map((operator) => (
                        <SelectItem key={operator} value={operator} className="font-mono">
                            {operator}
                        </SelectItem>
                    ))}
                </SelectContent>
            </Select>
            {choices.length > 0 ? (
                <Select
                    items={choices.map(({ code, label }) => ({ value: code, label }))}
                    value={condition.value}
                    onValueChange={(picked) => onChange({ ...condition, value: String(picked) })}
                >
                    <SelectTrigger aria-label={t.value} className="w-40 min-w-0">
                        <SelectValue placeholder={t.value} className="truncate" />
                    </SelectTrigger>
                    <SelectContent>
                        {choices.map(({ code, label }) => (
                            <SelectItem key={code} value={code}>
                                {label}
                            </SelectItem>
                        ))}
                    </SelectContent>
                </Select>
            ) : (
                <Input
                    aria-label={t.value}
                    placeholder={t.value}
                    className="w-32"
                    value={condition.value}
                    onChange={(event) => onChange({ ...condition, value: event.target.value })}
                />
            )}
            {units.length === 1 ? <span className="text-muted-foreground font-mono text-sm">{units[0]}</span> : null}
            {units.length > 1 ? (
                <Select
                    value={condition.unit}
                    onValueChange={(picked) => onChange({ ...condition, unit: String(picked) })}
                >
                    <SelectTrigger aria-label={t.unit} className="w-28 font-mono">
                        <SelectValue placeholder={t.unit} />
                    </SelectTrigger>
                    <SelectContent>
                        {units.map((unit) => (
                            <SelectItem key={unit} value={unit} className="font-mono">
                                {unit}
                            </SelectItem>
                        ))}
                    </SelectContent>
                </Select>
            ) : null}
            {point && needsUnit(point) && units.length === 0 ? (
                <Input
                    aria-label={t.unit}
                    placeholder={t.unit}
                    className="w-28 font-mono"
                    value={condition.unit}
                    onChange={(event) => onChange({ ...condition, unit: event.target.value })}
                />
            ) : null}
            <Button
                type="button"
                variant="ghost"
                size="icon"
                aria-label={fill(t.removeCondition, { label: point?.label ?? '' })}
                onClick={onRemove}
            >
                <XIcon aria-hidden="true" />
            </Button>
            {missing ? <FieldDescription className="basis-full">{t.lacks[missing]}</FieldDescription> : null}
        </div>
    );
}

/** The conditions of the query or of one group: each with its row, whether all or any match, and one more to add. */
function Conditions({
    id,
    legend,
    points,
    value,
    more,
    onChange,
    onRemove,
    children,
}: Readonly<{
    id: string;
    legend: string;
    points: readonly BuildPoint[];
    value: Group;
    /** Whether something else is matched beside the conditions, so that one condition is a choice too. */
    more?: boolean;
    onChange: (group: Group) => void;
    /** Takes the group away, where this is one. */
    onRemove?: () => void;
    children?: ReactNode;
}>) {
    const t = useViewerMessages().build;
    const { all, conditions } = value;
    const first = points[0];
    return (
        <FieldSet>
            <div className="flex flex-wrap items-center gap-3">
                <FieldLegend variant="label" className="mb-0">
                    {legend}
                </FieldLegend>
                {conditions.length > 1 || (more && conditions.length > 0) ? (
                    <SegmentedChoice
                        label={fill(t.matchOf, { legend })}
                        name={`match-${id}`}
                        choices={[
                            { value: 'all', label: t.matchAll },
                            { value: 'any', label: t.matchAny },
                        ]}
                        value={all ? 'all' : 'any'}
                        onChange={(picked) => onChange({ all: picked === 'all', conditions })}
                    />
                ) : null}
                {onRemove ? (
                    <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="ml-auto"
                        aria-label={fill(t.removePoint, { label: legend })}
                        onClick={onRemove}
                    >
                        <XIcon aria-hidden="true" />
                    </Button>
                ) : null}
            </div>
            <div className="flex flex-col gap-2">
                {conditions.map((condition, index) => (
                    <ConditionRow
                        key={`${String(index)}:${condition.key}`}
                        id={`${id}-${String(index)}`}
                        condition={condition}
                        points={points}
                        onChange={(changed) =>
                            onChange({ all, conditions: conditions.map((old, at) => (at === index ? changed : old)) })
                        }
                        onRemove={() => onChange({ all, conditions: conditions.filter((_, at) => at !== index) })}
                    />
                ))}
            </div>
            {children}
            <div>
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={!first}
                    onClick={() =>
                        first &&
                        onChange({
                            all,
                            conditions: [...conditions, blankOn(first)],
                        })
                    }
                >
                    <PlusIcon aria-hidden="true" />
                    {t.addCondition}
                </Button>
            </div>
        </FieldSet>
    );
}

/** The form over one template's data points: what the query returns, what it reads and compares, its order and limit. */
function Form({ built, spec, onChange }: Readonly<{ built: Built; spec: Spec; onChange: (spec: Spec) => void }>) {
    const t = useViewerMessages().build;
    const locale = useLocale();
    const { number } = useFormat();
    const points = built.points;
    const unused = points.find((point) => !spec.points.includes(point.key));
    const first = points[0];
    const values = [...spec.conditions, ...spec.groups.flatMap((group) => group.conditions)];
    const bounded = values.some(({ key }) => points.some((point) => point.key === key && canBeBound(point)));
    const leftOut = Object.entries(built.leftOut);
    const left = leftOut.reduce((sum, [, count]) => sum + (count ?? 0), 0);
    return (
        <FieldGroup>
            {left > 0 ? (
                <FieldDescription>
                    {fill(counted(locale, left, t.leftOut, number(left)), {
                        types: leftOut.map(([type]) => type).join(', '),
                    })}
                </FieldDescription>
            ) : null}
            <FieldSet>
                <FieldLegend variant="label">{t.returns}</FieldLegend>
                <RadioGroup
                    value={spec.shape}
                    onValueChange={(value) => onChange({ ...spec, shape: value as Shape })}
                    className="grid grid-cols-2 gap-3"
                >
                    {SHAPES.map((shape) => (
                        <FieldLabel key={shape} htmlFor={`shape-${shape}`}>
                            <Field orientation="horizontal">
                                <RadioGroupItem value={shape} id={`shape-${shape}`} />
                                <FieldContent>
                                    <span className="font-medium">{t.shapes[shape]}</span>
                                    <FieldDescription>{t.shapeLines[shape]}</FieldDescription>
                                </FieldContent>
                            </Field>
                        </FieldLabel>
                    ))}
                </RadioGroup>
            </FieldSet>
            {spec.shape === 'points' ? (
                <FieldSet>
                    <FieldLegend variant="label">{t.points}</FieldLegend>
                    {spec.points.length === 0 ? <p className="text-muted-foreground text-sm">{t.noPoints}</p> : null}
                    <div className="flex flex-col gap-2">
                        {spec.points.map((key, index) => {
                            const point = points.find((candidate) => candidate.key === key);
                            return (
                                <div key={key} className="flex items-center gap-2">
                                    <PointSelect
                                        id={`point-${String(index)}`}
                                        label={t.point}
                                        points={points}
                                        value={key}
                                        onChange={(picked) =>
                                            onChange({
                                                ...spec,
                                                points: spec.points.map((old) => (old === key ? picked : old)),
                                            })
                                        }
                                    />
                                    <Button
                                        type="button"
                                        variant="ghost"
                                        size="icon"
                                        aria-label={fill(t.removePoint, { label: point?.label ?? key })}
                                        onClick={() =>
                                            onChange({ ...spec, points: spec.points.filter((old) => old !== key) })
                                        }
                                    >
                                        <XIcon aria-hidden="true" />
                                    </Button>
                                </div>
                            );
                        })}
                    </div>
                    <div>
                        <Button
                            type="button"
                            variant="outline"
                            size="sm"
                            disabled={!unused}
                            onClick={() => unused && onChange({ ...spec, points: [...spec.points, unused.key] })}
                        >
                            <PlusIcon aria-hidden="true" />
                            {t.addPoint}
                        </Button>
                    </div>
                </FieldSet>
            ) : null}
            <Conditions
                id="condition"
                legend={t.conditions}
                points={points}
                value={{ all: spec.all, conditions: spec.conditions }}
                more={spec.groups.length > 0}
                onChange={(changed) => onChange({ ...spec, ...changed })}
            >
                {spec.groups.map((group, index) => (
                    <div key={index} className="rounded-lg border p-3">
                        <Conditions
                            id={`group-${String(index)}`}
                            legend={fill(t.group, { number: index + 1 })}
                            points={points}
                            value={group}
                            onChange={(changed) =>
                                onChange({
                                    ...spec,
                                    groups: spec.groups.map((old, at) => (at === index ? changed : old)),
                                })
                            }
                            onRemove={() => onChange({ ...spec, groups: spec.groups.filter((_, at) => at !== index) })}
                        />
                    </div>
                ))}
                {values.length > 0 ? (
                    <FieldDescription>
                        {[t.valueHint, bounded ? t.boundHint : ''].filter(Boolean).join(' ')}
                    </FieldDescription>
                ) : null}
            </Conditions>
            <div>
                <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    disabled={!first}
                    onClick={() =>
                        first &&
                        onChange({
                            ...spec,
                            groups: [...spec.groups, { all: false, conditions: [blankOn(first)] }],
                        })
                    }
                >
                    <PlusIcon aria-hidden="true" />
                    {t.addGroup}
                </Button>
            </div>
            <FieldSet>
                <div className="flex flex-wrap items-center gap-3">
                    <FieldLegend variant="label" className="mb-0">
                        {t.about}
                    </FieldLegend>
                    <SegmentedChoice
                        label={t.about}
                        name="about"
                        choices={[
                            { value: 'patient', label: t.aboutPatient },
                            { value: 'everyone', label: t.aboutEveryone },
                        ]}
                        value={spec.everyone ? 'everyone' : 'patient'}
                        onChange={(picked) => onChange({ ...spec, everyone: picked === 'everyone' })}
                    />
                </div>
                <FieldDescription>{t.aboutLine}</FieldDescription>
            </FieldSet>
            {spec.shape === 'count' ? null : (
                <div className="grid gap-4 sm:grid-cols-2">
                    {spec.shape === 'ehrs' ? null : (
                        <Field>
                            <FieldLabel htmlFor="order">{t.order}</FieldLabel>
                            <Select
                                items={(['newest', 'oldest', 'none'] as const).map((order) => ({
                                    value: order,
                                    label: t.orders[order],
                                }))}
                                value={spec.order}
                                onValueChange={(value) => onChange({ ...spec, order: value as Order })}
                            >
                                <SelectTrigger id="order">
                                    <SelectValue />
                                </SelectTrigger>
                                <SelectContent>
                                    {(['newest', 'oldest', 'none'] as const).map((order) => (
                                        <SelectItem key={order} value={order}>
                                            {t.orders[order]}
                                        </SelectItem>
                                    ))}
                                </SelectContent>
                            </Select>
                        </Field>
                    )}
                    <Field>
                        <FieldLabel htmlFor="limit">{t.limit}</FieldLabel>
                        <Input
                            id="limit"
                            inputMode="numeric"
                            value={spec.limit}
                            onChange={(event) => onChange({ ...spec, limit: event.target.value.replaceAll(/\D/g, '') })}
                        />
                    </Field>
                </div>
            )}
        </FieldGroup>
    );
}

/**
 * The query builder: a template, what the query returns, the data points it reads and the conditions
 * on them. The AQL beside the form is what Run sends, every compared value a parameter in the POST
 * body. The CDR's own parser checks it as it changes, and it can be saved as a stored query.
 */
export default function Build({ templates, template, built, run, patients }: Readonly<Props>) {
    const t = useViewerMessages().build;
    const q = useViewerMessages().query;
    const read = built?.state === 'read' ? built.value : null;
    const [spec, setSpec] = useState<Spec>(() => {
        const back = handedOver('build');
        return back !== null && back.template === template ? back.spec : started(read);
    });
    useEffect(taken, []);
    const [checked, setChecked] = useState<AqlChecked | null>(null);
    const [saving, setSaving] = useState(false);
    const composed = useMemo(() => (read ? compose(read, spec) : null), [read, spec]);
    const form = useForm({ template: template ?? '', aql: '', parameters: {} as Record<string, string>, page: 0 });
    const aql = composed?.aql ?? '';
    useEffect(() => {
        if (aql === '') return;
        const controller = new AbortController();
        const timer = globalThis.setTimeout(() => {
            void checkAql(aql, controller.signal).then((answer) => {
                if (answer) setChecked(answer);
            });
        }, SETTLE_MS);
        return () => {
            globalThis.clearTimeout(timer);
            controller.abort();
        };
    }, [aql]);
    const open = read !== null && unfinished(read, spec);
    const valid = composed !== null && !open && checked !== null && checked.diagnostics.length === 0;
    const ran = useRan<Composed | null>(composed);
    const asked = ran.of;
    const send = (asked: Composed, page: number) => {
        if (!template) return;
        form.transform(() => ({ template, aql: asked.aql, parameters: asked.parameters, page }));
        form.post('/queries/build', {
            preserveState: true,
            preserveScroll: true,
            onSuccess: () => ran.keep(asked),
        });
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (composed && !open) send(composed, 0);
    };
    const list = templates.state === 'read' ? templates.value : [];
    return (
        <>
            <Head title={t.title} />
            <form onSubmit={submit} className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        <div className="flex flex-wrap gap-2">
                            <Button
                                type="button"
                                variant="outline"
                                disabled={composed === null || open}
                                onClick={() => {
                                    if (!composed || !template) return;
                                    handOver('aql', { ...composed, template, spec });
                                    router.get('/queries/aql');
                                }}
                            >
                                <CodeIcon aria-hidden="true" />
                                {t.openAql}
                            </Button>
                            <Button type="button" variant="outline" disabled={!valid} onClick={() => setSaving(true)}>
                                <SaveIcon aria-hidden="true" />
                                {q.save}
                            </Button>
                        </div>
                    }
                    primary={
                        <Button type="submit" disabled={!valid || form.processing}>
                            <PlayIcon aria-hidden="true" />
                            {q.run}
                        </Button>
                    }
                />
                <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
                    <Card>
                        <CardHeader>
                            <CardTitle>{t.template}</CardTitle>
                            <CardDescription>{t.templateLine}</CardDescription>
                        </CardHeader>
                        <CardContent className="flex flex-col gap-6">
                            {templates.state === 'failed' ? <FailureNote failure={templates.failure} /> : null}
                            {templates.state === 'read' && list.length === 0 ? (
                                <p className="text-muted-foreground text-sm">{t.noTemplates}</p>
                            ) : null}
                            {list.length > 0 ? (
                                <Select
                                    value={template ?? ''}
                                    onValueChange={(picked) =>
                                        router.get(
                                            '/queries/build',
                                            { template: String(picked) },
                                            { preserveScroll: true },
                                        )
                                    }
                                >
                                    <SelectTrigger aria-label={t.template} className="w-full">
                                        <SelectValue placeholder={t.pickTemplate} />
                                    </SelectTrigger>
                                    <SelectContent>
                                        {list.map((option) => (
                                            <SelectItem key={option.id} value={option.id}>
                                                {option.id}
                                            </SelectItem>
                                        ))}
                                    </SelectContent>
                                </Select>
                            ) : null}
                            {built?.state === 'failed' ? <FailureNote failure={built.failure} /> : null}
                            {read ? <Form built={read} spec={spec} onChange={setSpec} /> : null}
                        </CardContent>
                    </Card>
                    <Card className="h-fit lg:sticky lg:top-4">
                        <CardHeader className="flex flex-row items-center justify-between gap-2">
                            <CardTitle>{t.aql}</CardTitle>
                            {composed ? <CopyButton text={composed.aql} label={t.copy} /> : null}
                        </CardHeader>
                        <CardContent className="flex flex-col gap-3">
                            {composed ? (
                                <>
                                    <AqlText label={t.aql}>{composed.aql}</AqlText>
                                    {open ? <p className="text-muted-foreground text-sm">{t.unfinished}</p> : null}
                                    {checked && !open ? <AqlStatus aql={composed.aql} checked={checked} /> : null}
                                </>
                            ) : (
                                <p className="text-muted-foreground text-sm">{t.pickTemplate}</p>
                            )}
                        </CardContent>
                    </Card>
                </div>
                <LoggedNote />
                <QueryResult
                    run={run}
                    patients={patients}
                    notRun={t.notRun}
                    built
                    changed={ran.changed}
                    busy={form.processing}
                    exported={asked && { action: '/queries/export', run: asked }}
                    onPage={asked && ((page) => send(asked, page))}
                />
            </form>
            {composed ? <SaveQueryDialog aql={composed.aql} open={saving} onOpenChange={setSaving} /> : null}
        </>
    );
}

Build.layout = (): FrameProps => ({ crumbs: [{ nav: 'query' }, { nav: 'build' }] });

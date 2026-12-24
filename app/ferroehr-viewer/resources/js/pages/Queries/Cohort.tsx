// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    Checkbox,
    CopyButton,
    DropdownMenu,
    DropdownMenuContent,
    DropdownMenuItem,
    DropdownMenuTrigger,
    Field,
    FieldError,
    FieldLabel,
    Input,
    LoggedNote,
    PageHeader,
    useFormat,
} from '@ferrohealth/ui';
import { Head, useForm } from '@inertiajs/react';
import { CodeIcon, PlusIcon, SaveIcon, SigmaIcon, XIcon } from 'lucide-react';
import { useState, type FormEvent, type ReactNode } from 'react';

import { AqlText } from '@/components/AqlText';
import { FailureNote } from '@/components/FailureNote';
import { SaveQueryDialog } from '@/components/SaveQueryDialog';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** What one step of a cohort counted (`views::cohort::Counted`). */
type CohortCounted = { kind: 'exactly'; n: number } | { kind: 'fewerThan'; n: number } | { kind: 'withheld' };

/** One criterion of a cohort (`views::cohort::Criterion`). */
type CohortCriterion =
    | { kind: 'problem'; code: string; subtypes: boolean }
    | { kind: 'result'; analyte: string; above: string; unit: string; days: number }
    | { kind: 'age'; years: number };

/** The page's props (`handlers::cohort::show` and `handlers::cohort::count`). */
type Props = {
    criteria: CohortCriterion[];
    /** The terminology server's text of each problem's concept it knows, by code. */
    names: Partial<Record<string, string>>;
    /** The instant of the counts. */
    counted: string;
    steps: Part<CohortCounted>[];
    total: Part<number>;
    aql: string | null;
};

/** A criterion as the form holds it: every field as text, the kind choosing which are sent. */
type Draft = {
    kind: CohortCriterion['kind'];
    code: string;
    subtypes: boolean;
    analyte: string;
    above: string;
    unit: string;
    days: string;
    years: string;
};

/** The empty criterion of `kind`. */
function blank(kind: Draft['kind']): Draft {
    return { kind, code: '', subtypes: true, analyte: '', above: '', unit: '', days: '30', years: '65' };
}

/** The form's criterion for a counted one. */
function drafted(criterion: CohortCriterion): Draft {
    if (criterion.kind === 'problem')
        return { ...blank('problem'), code: criterion.code, subtypes: criterion.subtypes };
    if (criterion.kind === 'result')
        return {
            ...blank('result'),
            analyte: criterion.analyte,
            above: criterion.above,
            unit: criterion.unit,
            days: String(criterion.days),
        };
    return { ...blank('age'), years: String(criterion.years) };
}

/** What the form posts for `draft`: the fields of its kind. */
function posted(draft: Draft): Record<string, unknown> {
    const whole = (text: string) => (/^\d+$/.test(text.trim()) ? Number(text.trim()) : null);
    if (draft.kind === 'problem') return { kind: 'problem', code: draft.code, subtypes: draft.subtypes };
    if (draft.kind === 'result')
        return {
            kind: 'result',
            analyte: draft.analyte,
            above: draft.above,
            unit: draft.unit,
            days: whole(draft.days),
        };
    return { kind: 'age', years: whole(draft.years) };
}

/** One criterion's line, as the counts name it. */
function useLine(names: Props['names']): (criterion: CohortCriterion) => string {
    const t = useViewerMessages().cohort;
    return (criterion) => {
        if (criterion.kind === 'problem')
            return fill(criterion.subtypes ? t.problemSubtypes : t.problem, {
                code: [criterion.code, names[criterion.code]].filter(Boolean).join(' '),
            });
        if (criterion.kind === 'result') return fill(t.result, { ...criterion });
        return fill(t.age, { years: criterion.years });
    };
}

/** A labelled field of a criterion row. */
function Labelled({
    id,
    label,
    error,
    className,
    children,
}: Readonly<{ id: string; label: string; error?: string; className?: string; children: ReactNode }>) {
    return (
        <Field data-invalid={error ? true : undefined} className={className}>
            <FieldLabel htmlFor={id} className="text-muted-foreground text-xs">
                {label}
            </FieldLabel>
            {children}
            <FieldError>{error}</FieldError>
        </Field>
    );
}

/** One criterion: its kind and the fields that kind reads. */
function CriterionRow({
    index,
    draft,
    names,
    errors,
    onChange,
    onRemove,
}: Readonly<{
    index: number;
    draft: Draft;
    names: Props['names'];
    errors: Partial<Record<string, string>>;
    onChange: (draft: Draft) => void;
    onRemove: () => void;
}>) {
    const t = useViewerMessages().cohort;
    const id = (field: string) => `criterion-${String(index)}-${field}`;
    const error = (field: string) => {
        const code = errors[`criteria.${String(index)}.${field}`];
        return code ? (t.errors[code] ?? t.errors.invalid) : undefined;
    };
    const text = (field: keyof Draft, label: string, className = 'min-w-24 flex-1', mono = false) => (
        <Labelled id={id(field)} label={label} error={error(field)} className={className}>
            <Input
                id={id(field)}
                className={mono ? 'font-mono' : undefined}
                value={String(draft[field])}
                onChange={(event) => onChange({ ...draft, [field]: event.target.value })}
            />
        </Labelled>
    );
    return (
        <div className="flex flex-col gap-2 rounded-lg border p-3">
            <div className="flex items-center justify-between">
                <span className="text-sm font-medium">{t.kinds[draft.kind]}</span>
                <Button type="button" variant="ghost" size="icon-sm" aria-label={t.remove} onClick={onRemove}>
                    <XIcon aria-hidden="true" />
                </Button>
            </div>
            <div className="flex flex-wrap items-end gap-3">
                {draft.kind === 'problem' ? (
                    <>
                        {text('code', t.code, 'min-w-40 flex-1', true)}
                        {names[draft.code.trim()] ? (
                            <span className="pb-2 text-sm">{names[draft.code.trim()]}</span>
                        ) : null}
                        <Field orientation="horizontal" className="w-auto pb-2">
                            <Checkbox
                                id={id('subtypes')}
                                checked={draft.subtypes}
                                onCheckedChange={(checked) => onChange({ ...draft, subtypes: checked === true })}
                            />
                            <FieldLabel htmlFor={id('subtypes')}>{t.subtypes}</FieldLabel>
                        </Field>
                    </>
                ) : null}
                {draft.kind === 'result' ? (
                    <>
                        {text('analyte', t.analyte)}
                        {text('above', t.above, 'w-24')}
                        {text('unit', t.unit, 'w-24', true)}
                        {text('days', t.days, 'w-32')}
                    </>
                ) : null}
                {draft.kind === 'age' ? text('years', t.years, 'w-40') : null}
            </div>
        </div>
    );
}

/** A count as the page writes it: the number, "fewer than" a small bound, or that the CDR withholds it. */
function useCount(): (counted: CohortCounted) => string {
    const t = useViewerMessages().cohort;
    const { number } = useFormat();
    return (counted) => {
        if (counted.kind === 'withheld') return t.withheld;
        return counted.kind === 'exactly' ? number(counted.n) : fill(t.fewerThan, { n: number(counted.n) });
    };
}

/** The counts after each criterion, against the EHRs the CDR holds, each with its bar. */
function Counts({ criteria, names, counted, steps, total }: Readonly<Omit<Props, 'aql'>>) {
    const t = useViewerMessages().cohort;
    const { number, time } = useFormat();
    const line = useLine(names);
    const count = useCount();
    const last = steps.at(-1);
    const all = total.state === 'read' ? total.value : null;
    const width = (counted: CohortCounted) =>
        all && counted.kind !== 'withheld' ? `${String(Math.max(2, (counted.n / all) * 100))}%` : '0%';
    const withheld = steps.some((step) => step.state === 'read' && step.value.kind === 'withheld');
    return (
        <Card>
            <CardHeader>
                <CardTitle>{t.matching}</CardTitle>
                <CardDescription>
                    {[
                        total.state === 'failed' ? null : fill(t.of, { total: all === null ? '-' : number(all) }),
                        fill(t.counted, { time: time(counted) }),
                    ]
                        .filter(Boolean)
                        .join(' · ')}
                </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-4">
                {total.state === 'failed' ? <FailureNote failure={total.failure} /> : null}
                <p className="text-4xl font-semibold tracking-tight tabular-nums">
                    {last?.state === 'read' ? (
                        count(last.value)
                    ) : (
                        <span className="text-muted-foreground text-base">{t.notCounted}</span>
                    )}
                </p>
                {criteria.length > 0 ? (
                    <ol className="flex flex-col gap-3">
                        {criteria.map((criterion, index) => {
                            const step = steps[index];
                            const label = index === 0 ? line(criterion) : fill(t.andStep, { step: line(criterion) });
                            return (
                                <li key={`${String(index)}:${criterion.kind}`} className="flex flex-col gap-1">
                                    <div className="flex items-baseline justify-between gap-3 text-sm">
                                        <span>{label}</span>
                                        <span className="font-medium tabular-nums">
                                            {step?.state === 'read' ? count(step.value) : null}
                                        </span>
                                    </div>
                                    {step?.state === 'failed' ? (
                                        <FailureNote failure={step.failure} />
                                    ) : (
                                        <div className="bg-muted h-2 overflow-hidden rounded-full" aria-hidden="true">
                                            <div
                                                className="bg-primary h-full rounded-full"
                                                style={{ width: step?.state === 'read' ? width(step.value) : '0%' }}
                                            />
                                        </div>
                                    )}
                                </li>
                            );
                        })}
                    </ol>
                ) : null}
                <div className="text-muted-foreground flex flex-col gap-1 text-xs">
                    <p>{t.small}</p>
                    {withheld ? <p>{t.withheldLine}</p> : null}
                    <p>{t.leftOut}</p>
                </div>
            </CardContent>
        </Card>
    );
}

/**
 * The cohort page: criteria in order, each count after them against the EHRs the CDR holds, and the
 * AQL the counts run. No record is opened: the CDR answers counts only, and with an age among the
 * criteria it counts through its own cohort query, which withholds a small count.
 */
export default function Cohort({ criteria, names, counted, steps, total, aql }: Readonly<Props>) {
    const t = useViewerMessages().cohort;
    const form = useForm<{ criteria: Draft[] }>({ criteria: criteria.map(drafted) });
    const [showing, setShowing] = useState(false);
    const [saving, setSaving] = useState(false);
    const errors: Partial<Record<string, string>> = form.errors;
    const drafts = form.data.criteria;
    const withAge = criteria.some((criterion) => criterion.kind === 'age');
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.transform((data) => ({ criteria: data.criteria.map(posted) }));
        form.post('/queries/cohort', { preserveState: true, preserveScroll: true });
    };
    const change = (index: number, draft: Draft) =>
        form.setData(
            'criteria',
            drafts.map((old, at) => (at === index ? draft : old)),
        );
    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    secondary={
                        aql ? (
                            <Button type="button" variant="outline" onClick={() => setShowing(!showing)}>
                                <CodeIcon aria-hidden="true" />
                                {showing ? t.hideAql : t.showAql}
                            </Button>
                        ) : undefined
                    }
                />
                <div className="grid gap-6 lg:grid-cols-[minmax(0,1fr)_minmax(0,1fr)]">
                    <form onSubmit={submit}>
                        <Card>
                            <CardHeader>
                                <CardTitle>{t.criteria}</CardTitle>
                            </CardHeader>
                            <CardContent className="flex flex-col gap-3">
                                {drafts.length === 0 ? <p className="text-muted-foreground text-sm">{t.none}</p> : null}
                                {drafts.map((draft, index) => (
                                    <div key={`${String(index)}:${draft.kind}`} className="flex flex-col gap-3">
                                        {index > 0 ? (
                                            <span className="text-muted-foreground text-xs font-medium uppercase">
                                                {t.and}
                                            </span>
                                        ) : null}
                                        <CriterionRow
                                            index={index}
                                            draft={draft}
                                            names={names}
                                            errors={errors}
                                            onChange={(changed) => change(index, changed)}
                                            onRemove={() =>
                                                form.setData(
                                                    'criteria',
                                                    drafts.filter((_, at) => at !== index),
                                                )
                                            }
                                        />
                                    </div>
                                ))}
                                <div>
                                    <DropdownMenu>
                                        <DropdownMenuTrigger
                                            render={
                                                <Button
                                                    type="button"
                                                    variant="outline"
                                                    size="sm"
                                                    disabled={drafts.length >= 8}
                                                />
                                            }
                                        >
                                            <PlusIcon aria-hidden="true" />
                                            {t.add}
                                        </DropdownMenuTrigger>
                                        <DropdownMenuContent align="start">
                                            {(['problem', 'result', 'age'] as const).map((kind) => (
                                                <DropdownMenuItem
                                                    key={kind}
                                                    onClick={() => form.setData('criteria', [...drafts, blank(kind)])}
                                                >
                                                    {t.kinds[kind]}
                                                </DropdownMenuItem>
                                            ))}
                                        </DropdownMenuContent>
                                    </DropdownMenu>
                                </div>
                                {errors.criteria ? (
                                    <FieldError>{t.errors[errors.criteria] ?? errors.criteria}</FieldError>
                                ) : null}
                                <div className="flex flex-wrap gap-2 border-t pt-4">
                                    <Button type="submit" disabled={drafts.length === 0 || form.processing}>
                                        <SigmaIcon aria-hidden="true" />
                                        {t.count}
                                    </Button>
                                    <Button
                                        type="button"
                                        variant="outline"
                                        disabled={!aql || withAge}
                                        title={withAge ? t.ageNotSaved : undefined}
                                        onClick={() => setSaving(true)}
                                    >
                                        <SaveIcon aria-hidden="true" />
                                        {t.save}
                                    </Button>
                                </div>
                            </CardContent>
                        </Card>
                    </form>
                    <Counts criteria={criteria} names={names} counted={counted} steps={steps} total={total} />
                </div>
                {aql && showing ? (
                    <Card>
                        <CardHeader className="flex flex-row items-center justify-between gap-2">
                            <CardTitle>{t.aql}</CardTitle>
                            <CopyButton text={aql} label={useViewerMessages().build.copy} />
                        </CardHeader>
                        <CardContent>
                            <AqlText label={t.aql}>{aql}</AqlText>
                        </CardContent>
                    </Card>
                ) : null}
                <LoggedNote />
            </div>
            {aql && !withAge ? <SaveQueryDialog aql={aql} open={saving} onOpenChange={setSaving} /> : null}
        </>
    );
}

Cohort.layout = (): FrameProps => ({ crumbs: [{ nav: 'query' }, { nav: 'cohort' }] });

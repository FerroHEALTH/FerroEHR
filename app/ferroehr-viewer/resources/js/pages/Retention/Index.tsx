// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Button,
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    ChoiceField,
    Field,
    FieldDescription,
    FieldError,
    FieldGroup,
    FieldLabel,
    Input,
    KeyText,
    PageHeader,
    Sheet,
    SheetContent,
    SheetDescription,
    SheetFooter,
    SheetHeader,
    SheetTitle,
    StatCards,
    Table,
    TableBody,
    TableCell,
    TableHead,
    TableHeader,
    TableRow,
    dateWriter,
    useFormat,
    useLocale,
    utcDay,
} from '@ferrohealth/ui';
import { Head, Link, useForm, usePage } from '@inertiajs/react';
import { PlusIcon } from 'lucide-react';
import { useState, type FormEvent } from 'react';

import { FailureNote } from '@/components/FailureNote';
import { RefusalAlert } from '@/components/RefusalAlert';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { recordHref } from '@/lib/ehr';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** What a period is counted from (`cdr::retention::Anchor`). */
type Anchor = 'last_commit' | 'death' | 'majority';

/** One period of the register (`views::retention::Rule`). */
type Rule = {
    jurisdiction: string;
    kind: string;
    category: string | null;
    origin: string | null;
    period: string;
    anchor: Anchor;
    source: string;
};

/** The patient a row names (`views::patients::Subject`). */
type Subject =
    | { state: 'none' }
    | {
          state: 'known';
          person: { name: string | null; birthDate: string | null; sex: string | null; subjectLast: string | null };
      }
    | { state: 'unlisted' }
    | { state: 'unread' };

/** One EHR whose period has run (`views::retention::DueRecord`). */
type DueRecord = {
    ehrId: string;
    subject: Subject;
    dueAt: string;
    kind: string;
    source: string;
    objectsDue: number;
    objectsHeld: number;
};

/** The page's props (`views::retention::Retention`). */
type Retention = { rules: Part<Rule[]>; due: Part<{ rows: DueRecord[]; more: boolean }> };

/** The error code of each field the handler names, in the page's words. */
type RuleErrors = Partial<Record<'jurisdiction' | 'kind' | 'years' | 'anchor' | 'source' | 'cdr', string>>;

/** Add a rule: a period for the register, posted to `POST /retention/rules`. */
function AddRule({ open, onOpenChange }: Readonly<{ open: boolean; onOpenChange: (open: boolean) => void }>) {
    const t = useViewerMessages().retention;
    const form = useForm({ jurisdiction: '', kind: 'EHR', category: '', years: '', anchor: 'last_commit', source: '' });
    const errors: RuleErrors = form.errors;
    const submit = (event: FormEvent) => {
        event.preventDefault();
        form.post('/retention/rules', { onSuccess: () => onOpenChange(false) });
    };
    const text = (field: 'jurisdiction' | 'category' | 'years' | 'source', label: string, line?: string) => {
        const error = field === 'category' ? undefined : errors[field];
        return (
            <Field data-invalid={error ? true : undefined}>
                <FieldLabel htmlFor={field}>{label}</FieldLabel>
                <Input
                    id={field}
                    autoComplete="off"
                    inputMode={field === 'years' ? 'numeric' : undefined}
                    aria-invalid={error ? true : undefined}
                    value={form.data[field]}
                    onChange={(event) => form.setData(field, event.target.value)}
                />
                {line ? <FieldDescription>{line}</FieldDescription> : null}
                {error ? <FieldError>{t.ruleErrors[field]}</FieldError> : null}
            </Field>
        );
    };
    return (
        <Sheet open={open} onOpenChange={onOpenChange}>
            <SheetContent size="md">
                <form onSubmit={submit} className="flex h-full flex-col">
                    <SheetHeader>
                        <SheetTitle>{t.addTitle}</SheetTitle>
                        <SheetDescription>{t.addLine}</SheetDescription>
                    </SheetHeader>
                    <FieldGroup className="flex-1 overflow-y-auto px-4">
                        <RefusalAlert code={errors.cdr} />
                        {text('jurisdiction', t.jurisdiction, t.jurisdictionLine)}
                        <ChoiceField
                            legend={t.appliesTo}
                            name="kind"
                            choices={(['EHR', 'COMPOSITION', 'EHR_STATUS', 'FOLDER'] as const).map((kind) => ({
                                value: kind,
                                title: t.kinds[kind] ?? kind,
                            }))}
                            value={form.data.kind}
                            onChange={(kind) => form.setData('kind', kind)}
                        />
                        {text('category', t.category, t.categoryLine)}
                        {text('years', t.keepsYears)}
                        <ChoiceField
                            legend={t.countedFrom}
                            name="anchor"
                            choices={(['last_commit', 'death', 'majority'] as const).map((anchor) => ({
                                value: anchor,
                                title: t.anchors[anchor],
                            }))}
                            value={form.data.anchor}
                            onChange={(anchor) => form.setData('anchor', anchor)}
                        />
                        {text('source', t.ground, t.groundLine)}
                    </FieldGroup>
                    <SheetFooter className="flex-row">
                        <Button type="submit" disabled={form.processing}>
                            {t.add}
                        </Button>
                        <Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
                            {t.cancel}
                        </Button>
                    </SheetFooter>
                </form>
            </SheetContent>
        </Sheet>
    );
}

/**
 * The retention page: the CDR's retention register, how long each kind of record is kept and on
 * which legal ground, and the EHRs whose period has run with no hold, oldest first.
 */
export default function RetentionPage({ retention }: Readonly<{ retention: Retention }>) {
    const t = useViewerMessages().retention;
    const { number, date } = useFormat();
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A date of birth is a calendar day, so it is written in no time zone of its own.
    const born = dateWriter(locale, 'UTC', preferences.dateFormat);
    const { rules, due } = retention;
    const [adding, setAdding] = useState(false);

    const appliesTo = (rule: Pick<Rule, 'kind' | 'category' | 'origin'>) =>
        [t.kinds[rule.kind] ?? rule.kind, rule.category, rule.origin].filter(Boolean).join(' · ');

    const kindOf = (row: DueRecord) => appliesTo({ kind: row.kind, category: null, origin: null });

    // A phone writes a value under the patient with its name in sight, since a date or a count alone says nothing there.
    // The table names it for a screen reader itself.
    const named = (label: string, value: string) => (
        <>
            <span aria-hidden="true">{label} </span>
            {value}
        </>
    );

    const patient = (row: DueRecord) => {
        const { subject } = row;
        if (subject.state !== 'known') {
            return (
                <span className="text-muted-foreground">{t[subject.state === 'unlisted' ? 'unlisted' : 'unread']}</span>
            );
        }
        const { name, birthDate, sex, subjectLast } = subject.person;
        const line = [sex, birthDate ? born.date(utcDay(birthDate)) : null, subjectLast ? `•••• ${subjectLast}` : null]
            .filter(Boolean)
            .join(' · ');
        return (
            <span className="flex flex-col">
                <Link href={recordHref(row.ehrId)} className="font-medium hover:underline">
                    {name ?? t.noCard}
                </Link>
                {line ? <span className="text-muted-foreground text-xs">{line}</span> : null}
            </span>
        );
    };

    const stats = [
        ...(due.state === 'read'
            ? [
                  {
                      id: 'due',
                      label: t.dueTitle,
                      value: due.value.more ? `${number(due.value.rows.length)}+` : number(due.value.rows.length),
                      line: t.dueLine,
                  },
              ]
            : []),
        ...(rules.state === 'read'
            ? [{ id: 'rules', label: t.rulesTitle, value: number(rules.value.length), line: t.rulesLine }]
            : []),
    ];

    return (
        <>
            <Head title={t.title} />
            <div className="flex flex-col gap-6">
                <PageHeader
                    title={t.title}
                    description={t.line}
                    primary={
                        <Button type="button" onClick={() => setAdding(true)}>
                            <PlusIcon aria-hidden="true" />
                            {t.addRule}
                        </Button>
                    }
                />
                <AddRule open={adding} onOpenChange={setAdding} />
                {stats.length > 0 ? <StatCards stats={stats} /> : null}
                <Card>
                    <CardHeader>
                        <CardTitle>{t.rulesTitle}</CardTitle>
                        <CardDescription>{t.rulesDescription}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        {rules.state === 'failed' ? (
                            <FailureNote failure={rules.failure} />
                        ) : rules.value.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.noRules}</p>
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.jurisdiction}</TableHead>
                                        <TableHead>{t.appliesTo}</TableHead>
                                        <TableHead phone="under">{t.keeps}</TableHead>
                                        <TableHead phone="under">{t.countedFrom}</TableHead>
                                        <TableHead phone="under">{t.ground}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {rules.value.map((rule) => (
                                        <TableRow
                                            key={`${rule.jurisdiction}-${rule.kind}-${rule.category}-${rule.origin}`}
                                        >
                                            <TableCell oneLine>{rule.jurisdiction}</TableCell>
                                            <TableCell
                                                under={[
                                                    { label: t.keeps, value: rule.period },
                                                    { label: t.countedFrom, value: t.anchors[rule.anchor] },
                                                    { label: t.ground, value: rule.source },
                                                ]}
                                            >
                                                <span className="wrap-break-word">
                                                    <KeyText text={appliesTo(rule)} />
                                                </span>
                                            </TableCell>
                                            <TableCell phone="under" oneLine className="tabular-nums">
                                                {rule.period}
                                            </TableCell>
                                            <TableCell phone="under" oneLine>
                                                {t.anchors[rule.anchor]}
                                            </TableCell>
                                            <TableCell phone="under" className="text-muted-foreground">
                                                {rule.source}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                    </CardContent>
                </Card>
                <Card>
                    <CardHeader>
                        <CardTitle>{t.dueTitle}</CardTitle>
                        <CardDescription>{t.dueDescription}</CardDescription>
                    </CardHeader>
                    <CardContent>
                        {due.state === 'failed' ? (
                            <FailureNote failure={due.failure} />
                        ) : due.value.rows.length === 0 ? (
                            <p className="text-muted-foreground text-sm">{t.noneDue}</p>
                        ) : (
                            <Table>
                                <TableHeader>
                                    <TableRow>
                                        <TableHead>{t.patient}</TableHead>
                                        <TableHead phone="under">{t.dueSince}</TableHead>
                                        <TableHead phone="under">{t.appliesTo}</TableHead>
                                        <TableHead phone="under" className="text-right">
                                            {t.objectsDue}
                                        </TableHead>
                                        <TableHead phone="under" className="text-right">
                                            {t.objectsHeld}
                                        </TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {due.value.rows.map((row) => (
                                        <TableRow key={`${row.ehrId}-${row.kind}`}>
                                            <TableCell
                                                under={[
                                                    { label: t.dueSince, value: named(t.dueSince, date(row.dueAt)) },
                                                    { label: t.appliesTo, value: kindOf(row) },
                                                    {
                                                        label: t.objectsDue,
                                                        value: named(t.objectsDue, number(row.objectsDue)),
                                                    },
                                                    {
                                                        label: t.objectsHeld,
                                                        value: named(t.objectsHeld, number(row.objectsHeld)),
                                                    },
                                                ]}
                                            >
                                                {patient(row)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine className="tabular-nums">
                                                {date(row.dueAt)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine>
                                                {kindOf(row)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine className="text-right tabular-nums">
                                                {number(row.objectsDue)}
                                            </TableCell>
                                            <TableCell phone="under" oneLine className="text-right tabular-nums">
                                                {number(row.objectsHeld)}
                                            </TableCell>
                                        </TableRow>
                                    ))}
                                </TableBody>
                            </Table>
                        )}
                        {due.state === 'read' && due.value.more ? (
                            <p className="text-muted-foreground mt-3 text-sm">
                                {fill(t.more, {
                                    count: counted(
                                        locale,
                                        due.value.rows.length,
                                        t.records,
                                        number(due.value.rows.length),
                                    ),
                                })}
                            </p>
                        ) : null}
                    </CardContent>
                </Card>
                <p className="text-muted-foreground text-sm">{t.disposal}</p>
            </div>
        </>
    );
}

RetentionPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'retention' }] });

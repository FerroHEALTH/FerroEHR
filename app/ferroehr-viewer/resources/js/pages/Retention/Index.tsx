// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Card,
    CardContent,
    CardDescription,
    CardHeader,
    CardTitle,
    PageHeader,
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
import { Head, Link, usePage } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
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

    const appliesTo = (rule: Pick<Rule, 'kind' | 'category' | 'origin'>) =>
        [t.kinds[rule.kind] ?? rule.kind, rule.category, rule.origin].filter(Boolean).join(' · ');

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
                <PageHeader title={t.title} description={t.line} />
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
                                        <TableHead>{t.keeps}</TableHead>
                                        <TableHead>{t.countedFrom}</TableHead>
                                        <TableHead>{t.ground}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {rules.value.map((rule) => (
                                        <TableRow
                                            key={`${rule.jurisdiction}-${rule.kind}-${rule.category}-${rule.origin}`}
                                        >
                                            <TableCell>{rule.jurisdiction}</TableCell>
                                            <TableCell>{appliesTo(rule)}</TableCell>
                                            <TableCell className="tabular-nums">{rule.period}</TableCell>
                                            <TableCell>{t.anchors[rule.anchor]}</TableCell>
                                            <TableCell className="text-muted-foreground whitespace-normal">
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
                                        <TableHead>{t.dueSince}</TableHead>
                                        <TableHead>{t.appliesTo}</TableHead>
                                        <TableHead className="text-right">{t.objectsDue}</TableHead>
                                        <TableHead className="text-right">{t.objectsHeld}</TableHead>
                                    </TableRow>
                                </TableHeader>
                                <TableBody>
                                    {due.value.rows.map((row) => (
                                        <TableRow key={`${row.ehrId}-${row.kind}`}>
                                            <TableCell>{patient(row)}</TableCell>
                                            <TableCell className="tabular-nums">{date(row.dueAt)}</TableCell>
                                            <TableCell>
                                                {appliesTo({ kind: row.kind, category: null, origin: null })}
                                            </TableCell>
                                            <TableCell className="text-right tabular-nums">
                                                {number(row.objectsDue)}
                                            </TableCell>
                                            <TableCell className="text-right tabular-nums">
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    ChartCard,
    DefinitionList,
    PageHeader,
    StatCards,
    Card,
    CardContent,
    CardHeader,
    CardTitle,
    dateWriter,
    useFormat,
    useLocale,
    utcDay,
    type Stat,
} from '@ferrohealth/ui';
import { Head, usePage } from '@inertiajs/react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { fill } from '@/lib/format';
import type { FrameProps } from '@/types/global';
import type { Part } from '@/types/view';

/** The EHRs (`views::dashboard::Ehrs`). */
type Ehrs = { total: number; thisWeek: number };

/** The operational templates by format (`views::dashboard::Templates`). */
type Templates = { adl14: number; adl2: number };

/** The stored queries by namespace (`views::dashboard::StoredQueries`). */
type StoredQueries = { total: number; namespaces: { name: string | null; queries: number }[] };

/** The compositions committed on one day (`views::dashboard::Day`). */
type Day = { day: string; committed: number };

/** The dashboard's props (`views::dashboard::Dashboard`), each part read on its own. */
type Dashboard = {
    ehrs: Part<Ehrs>;
    compositions: Part<number>;
    templates: Part<Templates>;
    storedQueries: Part<StoredQueries>;
    committed: Part<Day[]>;
};

/** What the CDR holds, what it took in each day and its stored queries; no patient appears here. */
export default function DashboardPage({ dashboard }: Readonly<{ dashboard: Dashboard }>) {
    const t = useViewerMessages().dashboard;
    const { number } = useFormat();
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A day of the chart is a calendar day of the site, so it is written in no time zone of its own.
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    const unread = (id: string, label: string): Stat => ({ id, label, value: '–', line: t.unread });
    const { ehrs, compositions, templates, storedQueries, committed } = dashboard;
    const today = committed.state === 'read' ? (committed.value.at(-1)?.committed ?? 0) : null;
    const stats: Stat[] = [
        ehrs.state === 'read'
            ? {
                  id: 'ehrs',
                  label: t.ehrs,
                  value: number(ehrs.value.total),
                  line: fill(t.ehrsLine, { count: number(ehrs.value.thisWeek) }),
              }
            : unread('ehrs', t.ehrs),
        compositions.state === 'read'
            ? {
                  id: 'compositions',
                  label: t.compositions,
                  value: number(compositions.value),
                  line: today === null ? undefined : fill(t.compositionsLine, { count: number(today) }),
              }
            : unread('compositions', t.compositions),
        templates.state === 'read'
            ? {
                  id: 'templates',
                  label: t.templates,
                  value: number(templates.value.adl14 + templates.value.adl2),
                  line: fill(t.templatesLine, {
                      adl14: number(templates.value.adl14),
                      adl2: number(templates.value.adl2),
                  }),
              }
            : unread('templates', t.templates),
        storedQueries.state === 'read'
            ? {
                  id: 'stored-queries',
                  label: t.storedQueries,
                  value: number(storedQueries.value.total),
                  line: fill(t.namespacesLine, { count: number(storedQueries.value.namespaces.length) }),
              }
            : unread('stored-queries', t.storedQueries),
    ];
    return (
        <>
            <Head title={t.title} />
            <PageHeader title={t.title} description={t.line} />
            <StatCards stats={stats} />
            {committed.state === 'read' ? (
                <ChartCard
                    title={t.committed}
                    description={t.committedLine}
                    data={committed.value}
                    xKey="day"
                    series={[{ key: 'committed', label: t.committedSeries }]}
                    summary={fill(t.committedSummary, {
                        total: number(committed.value.reduce((sum, day) => sum + day.committed, 0)),
                        days: committed.value.length,
                    })}
                    formatX={(iso) => day.date(utcDay(iso))}
                />
            ) : (
                <FailureNote failure={committed.failure} />
            )}
            <Card>
                <CardHeader>
                    <CardTitle>{t.byNamespace}</CardTitle>
                </CardHeader>
                <CardContent>
                    {storedQueries.state === 'read' ? (
                        storedQueries.value.namespaces.length > 0 ? (
                            <DefinitionList
                                items={storedQueries.value.namespaces.map((namespace) => ({
                                    id: namespace.name ?? '',
                                    label: namespace.name ?? t.noNamespace,
                                    value: number(namespace.queries),
                                }))}
                            />
                        ) : (
                            <p className="text-muted-foreground text-sm">{t.noQueries}</p>
                        )
                    ) : (
                        <FailureNote failure={storedQueries.failure} />
                    )}
                </CardContent>
            </Card>
        </>
    );
}

DashboardPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'dashboard' }] });

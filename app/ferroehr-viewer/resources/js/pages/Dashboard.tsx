// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import {
    Alert,
    AlertDescription,
    AlertTitle,
    DefinitionList,
    OverviewPage,
    PageHeader,
    StatusBadge,
    type AttentionItem,
    type OverviewStat,
    type OverviewStats,
    buttonVariants,
    dateWriter,
    useFormat,
    useLocale,
    utcDay,
} from '@ferrohealth/ui';
import { Head, Link, usePage } from '@inertiajs/react';
import { SearchIcon } from 'lucide-react';

import { FailureNote } from '@/components/FailureNote';
import { useViewerMessages } from '@/lang';
import { counted, fill } from '@/lib/format';
import { useReach } from '@/lib/reach';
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

/** The CDR as its status document states it (`views::dashboard::Server`). */
type Server = { status: string; release: string; restApi: string };

/** The dashboard's props (`views::dashboard::Dashboard`), each part read on its own. */
type Dashboard = {
    ehrs: Part<Ehrs>;
    compositions: Part<number>;
    templates: Part<Templates>;
    storedQueries: Part<StoredQueries>;
    committed: Part<Day[]>;
    server: Part<Server>;
};

/**
 * The overview: what the CDR holds, what needs attention, what it took in each day, its stored queries and
 * its status. No patient appears here.
 */
export default function DashboardPage({ dashboard }: Readonly<{ dashboard: Dashboard }>) {
    const messages = useViewerMessages();
    const t = messages.dashboard;
    const failure = messages.failure;
    const { records } = useReach();
    const { number } = useFormat();
    const locale = useLocale();
    const { preferences } = usePage().props;
    // A day of the chart is a calendar day of the site, so it is written in no time zone of its own.
    const day = dateWriter(locale, 'UTC', preferences.dateFormat);
    const unread = (id: string, label: string): OverviewStat => ({ id, label, value: '–', line: t.unread });
    const { ehrs, compositions, templates, storedQueries, committed, server } = dashboard;
    const today = committed.state === 'read' ? (committed.value.at(-1)?.committed ?? 0) : null;
    const stats: OverviewStats = [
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
                  line: today === null ? t.compositionsAll : fill(t.compositionsLine, { count: number(today) }),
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
                  line: counted(
                      locale,
                      storedQueries.value.namespaces.length,
                      t.namespacesLine,
                      number(storedQueries.value.namespaces.length),
                  ),
              }
            : unread('stored-queries', t.storedQueries),
    ];
    // Every read that failed, and a CDR that is not up, each one row; Help says where to report it.
    const parts: [string, Part<unknown>][] = [
        ['ehrs', ehrs],
        ['compositions', compositions],
        ['templates', templates],
        ['storedQueries', storedQueries],
        ['committed', committed],
        ['server', server],
    ];
    const attention: AttentionItem[] = parts.flatMap(([id, part]) =>
        part.state === 'failed'
            ? [
                  {
                      id,
                      title: fill(t.unreadItem, { part: t.parts[id] ?? id }),
                      meta: failure[part.failure.kind],
                      tone: 'bad' as const,
                      state: t.failed,
                      href: '/help',
                  },
              ]
            : [],
    );
    if (server.state === 'read' && server.value.status !== 'UP') {
        attention.push({
            id: 'status',
            title: fill(t.statusItem, { status: server.value.status }),
            tone: 'warn',
            state: t.notUp,
            href: '/help',
        });
    }
    if (!records) {
        return (
            <>
                <Head title={t.title} />
                <div className="flex flex-col gap-6">
                    <PageHeader title={t.title} />
                    <Alert>
                        <AlertTitle>{messages.reach.noRecords}</AlertTitle>
                        <AlertDescription>{messages.reach.noRecordsLine}</AlertDescription>
                    </Alert>
                </div>
            </>
        );
    }
    return (
        <>
            <Head title={t.title} />
            <OverviewPage
                description={t.line}
                primary={
                    <Link href="/patients" className={buttonVariants()}>
                        <SearchIcon aria-hidden="true" />
                        {messages.patients.find}
                    </Link>
                }
                stats={stats}
                attention={{ items: attention, empty: t.nothing }}
                charts={[
                    committed.state === 'read'
                        ? {
                              title: t.committed,
                              description: t.committedLine,
                              data: committed.value,
                              xKey: 'day',
                              series: [{ key: 'committed', label: t.committedSeries }],
                              summary: fill(t.committedSummary, {
                                  total: number(committed.value.reduce((sum, day) => sum + day.committed, 0)),
                                  days: committed.value.length,
                              }),
                              formatX: (iso) => day.date(utcDay(iso)),
                          }
                        : {
                              title: t.committed,
                              description: t.committedLine,
                              data: [],
                              xKey: 'day',
                              series: [{ key: 'committed', label: t.committedSeries }],
                              summary: t.committedUnread,
                          },
                ]}
                details={{
                    status: {
                        title: t.server,
                        children:
                            server.state === 'read' ? (
                                <DefinitionList
                                    items={[
                                        {
                                            id: 'status',
                                            label: t.serverStatus,
                                            value:
                                                server.value.status === 'UP' ? (
                                                    <StatusBadge tone="ok">{t.up}</StatusBadge>
                                                ) : (
                                                    <StatusBadge tone="warn">{server.value.status}</StatusBadge>
                                                ),
                                        },
                                        { id: 'release', label: t.serverRelease, value: server.value.release },
                                        { id: 'rest', label: t.serverRestApi, value: server.value.restApi },
                                    ]}
                                />
                            ) : (
                                <FailureNote failure={server.failure} />
                            ),
                    },
                    table: {
                        title: t.byNamespace,
                        children:
                            storedQueries.state === 'read' ? (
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
                            ),
                    },
                }}
            />
        </>
    );
}

DashboardPage.layout = (): FrameProps => ({ crumbs: [{ nav: 'dashboard' }] });

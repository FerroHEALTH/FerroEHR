// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Server/Activity.tsx` in English. */
export const serverActivity = {
    title: 'Activity',
    line: 'What the CDR does now, as it last sampled its gauges.',
    inFlight: 'Requests in flight',
    connections: 'Database connections in use',
    ofTotal: (total: string) => `of ${total}`,
    tasks: 'Runtime tasks',
    queue: (depth: string) => `${depth} waiting in the global queue`,
    workers: (count: string) => `${count} worker threads`,
    memory: 'Resident memory',
    pools: 'Database pools',
    pool: 'Pool',
    inUse: 'In use',
    idle: 'Idle',
    note: 'Sessions and running queries are not listed: the CDR keeps no record of them.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    serverActivity: 'Activity',
};

declare module '@/lang/compose' {
    interface PageMessages {
        serverActivity: typeof serverActivity;
    }
    interface PageNav {
        serverActivity: string;
    }
}

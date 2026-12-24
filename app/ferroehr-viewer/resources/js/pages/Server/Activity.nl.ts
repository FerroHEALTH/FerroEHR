// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Activity.en';

/** The words of `pages/Server/Activity.tsx` in Dutch. */
export const serverActivity: typeof en.serverActivity = {
    title: 'Activiteit',
    line: 'Wat het CDR nu doet, zoals het zijn meters het laatst bemonsterde.',
    inFlight: 'Lopende verzoeken',
    connections: 'Databaseverbindingen in gebruik',
    ofTotal: (total: string) => `van ${total}`,
    tasks: 'Runtime-taken',
    queue: (depth: string) => `${depth} wachtend in de globale wachtrij`,
    workers: (count: string) => `${count} werkthreads`,
    memory: 'Residentgeheugen',
    pools: 'Databasepools',
    pool: 'Pool',
    inUse: 'In gebruik',
    idle: 'Vrij',
    note: 'Sessies en lopende queries staan er niet bij: het CDR houdt ze niet bij.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverActivity: 'Activiteit',
};

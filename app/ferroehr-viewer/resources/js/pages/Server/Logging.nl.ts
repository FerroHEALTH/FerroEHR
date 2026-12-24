// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Logging.en';

/** The words of `pages/Server/Logging.tsx` in Dutch. */
export const serverLogging: typeof en.serverLogging = {
    title: 'Logging',
    line: 'Het niveau waarop het CDR logt, per module. Verhoog het terwijl u een probleem onderzoekt; de regels gaan naar uw logstack, zonder klinische waarden.',
    levels: 'Logniveaus',
    reset: 'Terug naar ingesteld',
    module: 'Module',
    level: 'Niveau',
    state: 'Stand',
    everything: 'Elke module',
    configured: 'Ingesteld',
    changed: 'Gewijzigd',
    filter: 'Filter',
    filterLine: 'Richtlijnen als module=niveau, gescheiden door komma’s.',
    filterError: 'Het CDR kan dit filter niet lezen.',
    boot: 'Ingesteld filter',
    save: 'Toepassen',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverLogging: 'Logging',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    filterSaved: 'Het CDR logt met het nieuwe filter.',
    filterReset: 'Het CDR logt weer met het ingestelde filter.',
};

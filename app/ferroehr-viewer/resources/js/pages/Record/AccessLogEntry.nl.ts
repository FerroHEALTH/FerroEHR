// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './AccessLogEntry.en';

/** The words of `pages/Record/AccessLogEntry.tsx` in Dutch. */
export const accessLogEntry: typeof en.accessLogEntry = {
    title: 'Vermelding in het toegangslog',
    back: 'Toegangslog',
    heading: '{action} door {who} op {date}',
    happened: 'Wat er gebeurde',
    accessor: 'Wie',
    kind: 'Soort',
    role: 'Rol',
    organisation: 'Organisatie',
    ground: 'Grond',
    purpose: 'Doel',
    action: 'Actie',
    operation: 'Operatie',
    refusal: 'Reden van weigering',
    client: 'Applicatie',
    requestId: 'Verzoek-id',
    reachedTitle: 'Wat er bereikt werd',
    reachedCaption: 'De onderdelen die deze toegang bereikte',
    object: 'Object',
    template: 'Template',
    version: 'Versie',
    delivered: 'Geleverd',
    yes: 'Ja',
    no: 'Achtergehouden',
    notApplicable: 'n.v.t.',
    nothing: 'Deze toegang bereikte geen onderdeel.',
    logged: 'De persoon ziet deze vermelding in het eigen toegangslog. Dat u haar hier opent, wordt ook vastgelegd.',
    tombstoneTitle: 'Vermelding verwijderd',
    tombstoneLine:
        'De vermelding van {recorded} is op {removed} verwijderd, toen haar bewaartermijn afliep. Het log houdt haar plaats.',
    removalGrounds: 'Gronden',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    accessLogEntry: 'Vermelding',
};

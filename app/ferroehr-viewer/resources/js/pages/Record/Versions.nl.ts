// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Versions.en';

/** The words of `pages/Record/Versions.tsx` in Dutch. */
export const versions: typeof en.versions = {
    title: '{name}: versies',
    line: '{template} · versieobject {object} · {count}',
    count: { one: '{count} versie', other: '{count} versies' },
    caption: 'De versies van deze compositie',
    version: 'Versie',
    committed: 'Vastgelegd',
    committer: 'Vastlegger',
    change: 'Wijziging',
    signature: 'Handtekening',
    compare: 'Vergelijken',
    signed: 'Ondertekend',
    unsigned: 'Niet ondertekend',
    base: 'Basis',
    shown: 'Getoond',
    between: 'v{from} naar v{to}',
    changes: 'Wijzigingen van v{from} naar v{to}',
    tally: '{added} toegevoegd, {removed} verwijderd',
    first: 'Deze versie is de basis: er is geen eerdere versie.',
    envelope: 'Envelop van versie {number}',
    received: 'Ontvangen van',
    committedThere: 'Daar vastgelegd',
    committerThere: 'Vastlegger daar',
    lifecycle: 'Levenscyclus',
    attestations: 'Attesteringen',
    description: 'Beschrijving van de wijziging',
    openLatest: 'Nieuwste openen',
    back: 'Terug naar de compositie',
    noChange: 'De twee versies leggen dezelfde waarden vast.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    versions: 'Versies',
};

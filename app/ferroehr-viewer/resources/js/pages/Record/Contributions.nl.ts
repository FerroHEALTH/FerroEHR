// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Contributions.en';

/** The words of `pages/Record/Contributions.tsx` in Dutch. */
export const contributions: typeof en.contributions = {
    tab: 'Bijdragen',
    title: 'Bijdragen',
    perDay: 'Bijdragen per dag',
    lastDays: { one: 'Laatste 30 dagen: {count} bijdrage', other: 'Laatste 30 dagen: {count} bijdragen' },
    series: 'Bijdragen',
    since: 'De nieuwste {count}, vanaf {day}. Oudere binnen deze 30 dagen staan niet in de grafiek.',
    summary: '{count} bijdragen in de laatste {days} dagen, per dag van vastleggen.',
    caption: 'De bijdragen van de laatste 30 dagen, nieuwste eerst',
    commitSeveral: 'Meerdere wijzigingen vastleggen',
    filter: 'Bijdragen filteren…',
    changeColumn: 'Wijziging',
    contribution: 'Bijdrage',
    committed: 'Vastgelegd',
    committer: 'Vastgelegd door',
    change: 'Soort wijziging',
    versions: 'Versies',
    count: 'Aantal',
    clear: 'Filters wissen',
    none: 'Geen bijdrage in de laatste 30 dagen.',
    unread: 'Het CDR gaf deze bijdrage niet.',
    composition: 'Een compositie',
    capped: 'De nieuwste {count} bijdragen van de laatste 30 dagen staan in de lijst.',
    kinds: { ehrStatus: 'EHR-status', ehrAccess: 'Toegangsinstellingen', directory: 'Mappen' },
    changes: {
        creation: 'Aanmaak',
        amendment: 'Correctie',
        modification: 'Wijziging',
        synthesis: 'Samenvoeging',
        deleted: 'Verwijderd',
        attestation: 'Bevestiging',
        unknown: 'Onbekend',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    contributions: 'Bijdragen',
};

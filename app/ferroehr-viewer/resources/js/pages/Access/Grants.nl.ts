// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Grants.en';

/** The words of `pages/Access/Grants.tsx` in Dutch. */
export const grants: typeof en.grants = {
    grantsTitle: 'Rollen en machtigingen',
    grantsLine:
        'Wat de beleidspartijen van het CDR toekennen, via AQL gelezen als u. Een beheerder leest elke beleidspartij; ieder ander krijgt een lege lijst.',
    show: 'Tonen',
    roles: 'Rollen',
    agents: 'Systeemagenten',
    filter: 'Filter op partij of machtiging',
    inForce: 'Van kracht',
    inForceOnly: 'Alleen van kracht',
    clear: 'Filter wissen',
    rolesCaption: 'De rollen die een machtiging hebben',
    agentsCaption: 'De systeemagenten en de zorgaanbieders namens wie zij handelen',
    role: 'Rol',
    performedBy: 'Vervuld door',
    grants: 'Machtigingen',
    qualifier: 'Voorwaarde',
    valid: 'Geldig',
    standings: { inForce: 'Ja', planned: 'Nog niet', ended: 'Beëindigd', never: 'Niet van kracht' },
    notRead: 'niet gelezen',
    agent: 'Agent',
    clientId: 'Client-id',
    issuer: 'Tokenuitgever',
    actsFor: 'Handelt namens',
    noRoles: 'Geen beleidspartij die u mag lezen heeft een machtiging.',
    noAgents: 'Geen systeemagent die u mag lezen is aan een client gekoppeld.',
    noMatch: 'Niets past bij dit filter.',
    capped: 'De lijst stopt bij {count}; het CDR kan er meer bevatten.',
    linksCapped:
        'De pagina leest hoogstens {count} koppelingen, dus een agent kan namens meer zorgaanbieders handelen dan zij toont.',
    unnamed: 'Geen naam',
    namesFailed: 'Het CDR gaf de namen van de partijen niet ({status}).',
    from: 'Vanaf {date}',
    until: 'Tot {date}',
    range: '{from} tot {until}',
    always: 'Altijd',
    give: 'Recht geven',
    giveRole: 'Deze rol geven',
    giveTitle: 'Recht geven',
    giveLine: 'Het CDR schrijft de rol voor de partij in het toegangsbeleid, en die geldt vanaf het volgende verzoek.',
    giveTo: 'Aan',
    giveSearch: 'Zoek op naam of identificatie',
    giveRoleLabel: 'Rol',
    giveFrom: 'Vanaf',
    giveUntil: 'Tot en met',
    giveUntilLine: 'Laat leeg voor geen laatste dag.',
    giveReason: 'Reden',
    giveConfirm: 'Recht geven',
    giveCancel: 'Annuleren',
    giveToError: 'Kies aan wie de rol gaat.',
    giveRoleError: 'Kies een rol.',
    giveFromError: 'Kies de eerste dag.',
    giveUntilError: 'De laatste dag valt op of na de eerste.',
    giveReasonError: 'Schrijf de reden als platte tekst zonder dubbele aanhalingstekens.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    grants: 'Rollen en machtigingen',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    grantGiven: 'Het CDR heeft de rol gegeven.',
};

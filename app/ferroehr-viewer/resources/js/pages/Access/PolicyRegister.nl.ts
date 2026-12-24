// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './PolicyRegister.en';

/** The words of `pages/Access/PolicyRegister.tsx` in Dutch. */
export const policyRegister: typeof en.policyRegister = {
    titles: { 'audit-categories': 'Auditcategorieën', 'access-delay': 'Toegangsvertraging' },
    lines: {
        'audit-categories': 'De EHDS-categorie van elke template en elk archetype, die het toegangslog vastlegt.',
        'access-delay':
            'Hoe lang een nieuw gegeven in deze categorieën voor de persoon wordt vastgehouden, volgens EHDS art. 3(3).',
    },
    version: 'Versie',
    numbered: 'Versie {number}',
    committed: 'Vastgelegd',
    by: 'Door',
    default: 'De standaard, door niemand vastgelegd',
    current: 'Huidig',
    edit: 'Bewerken',
    enabled: 'Vertraging',
    on: 'Aan',
    off: 'Uit',
    categories: 'Categorieën',
    maxDelay: 'Langste vertraging',
    shipped: 'De eigen indeling van FerroEHR',
    shippedOn: 'Geldt zolang dit register geen template en geen archetype noemt',
    national: 'Nationale categorieën',
    templates: 'Templates',
    archetypes: 'Archetypes',
    none: 'Geen',
    noCategory: 'Geen categorie',
    versions: 'Versies',
    versionsCaption: 'De versies van dit register, nieuwste eerst',
    show: 'Tonen',
    showOf: 'Versie {number} tonen',
    document: 'Document',
    documentLine: 'Het hele register als JSON. Het vervangt versie {number} en geldt vanaf het volgende verzoek.',
    save: 'Register vervangen',
    cancel: 'Annuleren',
    json: 'Dit is geen geldige JSON.',
    refused: 'Het CDR weigerde dit document',
    stale: 'Iemand anders wijzigde het register eerder',
    again: 'Opnieuw beginnen vanaf versie {number}',
};

/** The pages' names in the sidebar and the breadcrumbs, in Dutch. */
export const nav: typeof en.nav = {
    auditCategories: 'Auditcategorieën',
    accessDelay: 'Toegangsvertraging',
};

export const notices: typeof en.notices = {
    registerReplaced: 'Het CDR heeft het register vervangen.',
};

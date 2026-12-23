// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Medication.en';

/** The words of `pages/Record/Medication.tsx` in Dutch. */
export const medication: typeof en.medication = {
    tab: 'Medicatie',
    title: 'Medicatie',
    caption: 'De medicatieopdrachten van dit dossier',
    medication: 'Medicatie',
    directions: 'Dosis en tijdstip',
    noDirections: 'Niet als tekst gegeven',
    route: 'Toedieningsweg',
    period: 'Periode',
    prescriber: 'Voorschrijver',
    status: 'Status',
    active: 'Actief',
    stopped: 'Gestopt',
    between: '{start} tot {stop}',
    from: 'Vanaf {start}',
    until: 'Tot {stop}',
    none: 'Het CDR gaf geen medicatieopdracht terug.',
    unnamed: 'Zonder naam',
    source: 'Gelezen uit openEHR-EHR-INSTRUCTION.medication_order.v3. Een gestopte opdracht houdt haar rij.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    medication: 'Medicatie',
};

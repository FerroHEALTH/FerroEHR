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
    states: {
        active: 'Actief',
        stopped: 'Gestopt',
        expired: 'Verlopen',
        cancelled: 'Geannuleerd',
        aborted: 'Afgebroken',
        completed: 'Voltooid',
        postponed: 'Uitgesteld',
        suspended: 'Onderbroken',
        unknown: 'Status niet bekend',
    },
    unnamedSteps: {
        one: '{count} stap in dit dossier beëindigde of onderbrak een opdracht en zegt niet welke.',
        other: '{count} stappen in dit dossier beëindigden of onderbraken een opdracht en zeggen niet welke.',
    },
    between: '{start} tot {stop}',
    from: 'Vanaf {start}',
    until: 'Tot {stop}',
    none: 'Het CDR gaf geen medicatieopdracht terug.',
    unnamed: 'Zonder naam',
    source: 'Gelezen uit versie 0 tot en met 3 van openEHR-EHR-INSTRUCTION.medication_order, en uit elke actie die een opdracht beëindigde of onderbrak. Een gestopte opdracht houdt haar rij.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    medication: 'Medicatie',
};

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './YourAccess.en';

/** The words of `pages/YourAccess.tsx` in Dutch. */
export const yourAccess: typeof en.yourAccess = {
    title: 'Uw toegang',
    line: 'Wie u bent voor het CDR, en wat deze sessie eraan mag vragen.',
    see: 'Bekijk uw toegang',
    who: 'Aangemeld',
    name: 'Naam',
    unnamed: 'De provider gaf geen naam',
    how: 'Hoe',
    decides: 'Wie beslist',
    decidesLine: 'Het CDR beslist over elk verzoek, op uw rollen en het toegangsbeleid.',
    scopesTitle: 'Wat deze sessie mag vragen',
    scopesLine: 'Een scope begrenst wat gevraagd mag worden. Hij geeft geen recht op het antwoord.',
    account: 'Een CDR-account heeft geen scopes: het CDR kijkt alleen naar de rollen van het account.',
    none: 'De provider gaf deze sessie geen scopes.',
    scope: 'Scope',
    meaning: 'Betekenis',
    resource: {
        template: '{what}: {acts}',
        composition: '{what} van {whose}: {acts}',
        aql: '{what} over {whose}: {acts}',
    },
    every: {
        template: 'alle templates',
        composition: 'alle composities',
        aql: 'alle queries',
    },
    some: {
        template: 'templates met de naam {pattern}',
        composition: 'composities van template {pattern}',
        aql: 'queries met de naam {pattern}',
    },
    whose: {
        patient: 'de patiënt die u koos',
        user: 'de patiënten die u mag zien',
        system: 'het hele CDR, zonder gebruiker',
    },
    acts: { create: 'maken', read: 'lezen', update: 'wijzigen', delete: 'verwijderen', search: 'zoeken' },
    readings: {
        launch: 'De viewer is vanuit een ander systeem gestart.',
        launchPatient: 'U kiest een patiënt wanneer u zich aanmeldt.',
        launchEpisode: 'U kiest een zorgepisode wanneer u zich aanmeldt.',
        identity: 'De viewer mag weten wie u bent.',
        renewal: 'De sessie mag worden verlengd zonder nieuwe aanmelding.',
        unknown: 'Het CDR geeft deze scope geen betekenis.',
    },
};

/** The page's name in the breadcrumbs and the command menu, in Dutch. */
export const nav: typeof en.nav = {
    yourAccess: 'Uw toegang',
};

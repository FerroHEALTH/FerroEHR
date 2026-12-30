// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './PartyForm.en';

/** The words of `pages/PartyForm.tsx` in Dutch. */
export const partyForm: typeof en.partyForm = {
    title: 'Nieuwe partij',
    line: 'Voeg een persoon, organisatie, groep, rol of agent toe aan de demografische opslag.',
    editTitle: '{name} bewerken',
    editLine: 'Wordt opgeslagen als versie {version}. De vorige versie blijft leesbaar.',
    kind: 'Soort',
    name: 'Naam',
    namePlaceholder: 'Naam',
    type: 'Type',
    typePlaceholder: 'Zorgeenheid, team, laboratorium',
    issuer: 'Naamruimte van de identificatie',
    issuerPlaceholder: 'acme.unit',
    identifier: 'Identificatie',
    identifierPlaceholder: 'W5',
    identifierKept: 'Laat leeg om de opgeslagen identificatie te houden.',
    fixed: 'Deze partij bewaart dit in een vorm die deze pagina niet kan wijzigen, dus het blijft zoals het is.',
    address: 'Adres',
    addressPlaceholder: 'Gebouw, verdieping',
    partOf: 'Onderdeel van',
    performer: 'Uitgevoerd door',
    searchPartOf: 'Zoek een organisatie op naam of identificatie',
    searchPerformer: 'Zoek wie haar uitvoert op naam of identificatie',
    unnamed: 'Geen naam',
    create: 'Partij aanmaken',
    save: 'Versie {version} opslaan',
    cancel: 'Annuleren',
    refusedParts: 'Waarden die het template niet toestaat',
    refusedPartsLine:
        'Het CDR kan elke wijziging van deze partij weigeren zolang een van deze waarden blijft staan. Kies een andere waarde.',
    keepValue: 'Behoud {value}',
    clearValue: 'Laat het weg',
    noOffer: 'Het template biedt geen andere waarde en de partij kan er niet zonder.',
    places: 'Het CDR weigert de partij bij:',
    errors: {
        refused: 'Het CDR weigert deze waarde.',
        refusedPart: 'Het template staat deze keuze niet toe.',
        name: 'Geef de partij een naam.',
        nameLength: 'Een naam bevat hoogstens 200 tekens.',
        kind: 'Kies de soort partij.',
        fixed: 'Deze pagina kan dit voor deze partij niet wijzigen.',
        partOf: 'Kies de partij uit wat een zoekopdracht vindt.',
        performer: 'Een rol noemt wie haar uitvoert.',
        version: 'Laad het formulier opnieuw om de nieuwste versie te bewerken.',
        stale: 'Er is een nieuwere versie opgeslagen sinds u het formulier opende. Laad het opnieuw om die versie te bewerken.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    editParty: 'Bewerken',
    newParty: 'Nieuwe partij',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    partOfRefused: 'Het CDR heeft de partij aangemaakt maar weigerde het onderdeel van. Kies het hier opnieuw.',
    partyCreated: 'Het CDR heeft de partij aangemaakt.',
    partySaved: 'Het CDR heeft de nieuwe versie van de partij opgeslagen.',
};

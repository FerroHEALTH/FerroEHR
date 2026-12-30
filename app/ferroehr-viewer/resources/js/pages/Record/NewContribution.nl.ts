// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './NewContribution.en';

/** The words of `pages/Record/NewContribution.tsx` in Dutch. */
export const newContribution: typeof en.newContribution = {
    title: 'Meerdere wijzigingen vastleggen',
    line: 'Eén bijdrage: het CDR neemt elke wijziging of geen.',
    back: 'Bijdragen',
    staged: 'Klaargezette wijzigingen',
    stage: 'Wijziging klaarzetten',
    creation: 'Nieuwe compositie',
    version: 'Nieuwe versie van een compositie',
    status: 'EHR-status',
    none: 'Er staat nog geen wijziging klaar.',
    changeTypes: { '249': 'Aanmaak', '250': 'Correctie', '251': 'Wijziging' } as Record<string, string>,
    step: '{name} v{from} naar v{to}',
    stepUnnumbered: '{name}, een nieuwe versie',
    edit: '{name} bewerken',
    editShort: 'Bewerken',
    remove: 'Deze wijziging weghalen: {name}',
    open: '{name} tonen',
    check: 'Controleer deze wijziging.',
    description: 'Omschrijving',
    changeType: 'Soort wijziging voor de audit',
    commit: { one: '{count} wijziging vastleggen', other: '{count} wijzigingen vastleggen' },
    unstaged:
        'Er staat een wijziging open die niet is klaargezet. Zet haar klaar of annuleer haar voor het vastleggen.',
    cancel: 'Annuleren',
    composition: 'Compositie',
    pickComposition: 'Kies een compositie',
    newest: 'De 50 nieuwste composities van het dossier.',
    noTemplate: 'Deze compositie noemt geen template, dus geen formulier kan haar bewerken.',
    add: 'Wijziging klaarzetten',
    update: 'Wijziging bijwerken',
    flat: 'FLAT',
    replaces: 'Vervangt versie {from}. Een versie die iemand anders intussen verving, wordt geweigerd met 412.',
    replacesUnnumbered: 'Een versie die iemand anders intussen verving, wordt geweigerd met 412.',
    nothing: 'Het formulier is leeg.',
    queryableTo: 'Doorzoekbaar: {value}',
    modifiableTo: 'Wijzigbaar: {value}',
    namespaceTo: 'Naamruimte van de patiënt: {value}',
    subjectNew: 'Een nieuw persoonsnummer',
    stale: 'Er is intussen een nieuwere versie van een van deze opgeslagen. Er is niets vastgelegd en je wijzigingen blijven staan: haal die wijziging weg en zet haar opnieuw klaar.',
    // A contribution the CDR refused for one of its changes.
    oneRefused: 'Het CDR heeft een van de wijzigingen geweigerd en dus geen enkele vastgelegd.',
    refused: 'Het CDR weigert deze wijziging: het template of het referentiemodel staat haar niet toe.',
    refusedAt: 'Het CDR weigert deze wijziging. Wat niet mag staat bij: {where}.',
    errors: {
        description: 'Vermeld waarom het dossier wijzigt.',
        descriptionLength: 'Houd de omschrijving onder 500 tekens.',
        changeType: 'Kies een soort wijziging.',
        count: 'Zet minstens één en hoogstens 20 wijzigingen klaar.',
        committer: 'Je account heeft geen naam om als vastlegger te noteren.',
        values: 'Het template weigert de compositie: controleer de velden.',
        template: 'Deze compositie noemt geen template, dus geen formulier kan haar bewerken.',
        version: 'Deze versie is niet meer de nieuwste. Haal de wijziging weg en zet haar opnieuw klaar.',
        territory: 'De locatie noemt geen land (site.territory), dat elke compositie vastlegt.',
        composer: 'Je account heeft geen naam om als opsteller te noteren.',
    } as Record<string, string>,
    refusals: {
        '400': 'Het CDR kon de bijdrage niet lezen. Er is niets vastgelegd.',
        '403': 'Het toegangsbeleid liet u een van de wijzigingen niet schrijven. Het kan een soort document voor een rol dichthouden, of een dossier. Er is niets vastgelegd.',
        '409': 'Het CDR bevat iets dat botst met een van de wijzigingen. Er is niets vastgelegd.',
        '422': 'Een template weigert een van de wijzigingen. Er is niets vastgelegd.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    newContribution: 'Meerdere wijzigingen vastleggen',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    contributionCommitted: 'Het CDR heeft elke wijziging als één bijdrage vastgelegd.',
};

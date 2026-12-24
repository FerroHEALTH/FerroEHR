// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './CompositionEdit.en';

/** The words of `pages/Record/CompositionEdit.tsx` in Dutch. */
export const compositionEdit: typeof en.compositionEdit = {
    title: '{name} bewerken als nieuwe versie',
    back: '{name}',
    template: 'Template',
    savesAs: 'Wordt opgeslagen als',
    version: 'Versie {next}',
    replaces: 'Vervangt',
    changeType: 'Soort wijziging',
    changeTypes: { '250': 'Correctie', '251': 'Wijziging' } as Record<string, string>,
    changeTypeLine: 'Een correctie verbetert de versie; een wijziging verandert wat ze vastlegt.',
    reason: 'Reden van de wijziging',
    reasonLine: 'Verplicht. Staat in de versiegeschiedenis.',
    note: 'Het CDR toetst de versie aan het template. Heeft iemand intussen een nieuwere versie opgeslagen, dan weigert het met 412 en blijft je invoer staan.',
    save: 'Versie {next} opslaan',
    saveNew: 'Nieuwe versie opslaan',
    cancel: 'Annuleren',
    noTemplate: 'Deze versie noemt geen template, dus geen formulier kan haar bewerken.',
    notOpened: 'Het formulier kan niet alles tonen wat deze versie bevat en bewerkt haar daarom niet.',
    stale: 'Iemand heeft een nieuwere versie opgeslagen sinds dit formulier openging. Je invoer blijft staan: open de nieuwste versie om die te bewerken.',
    errors: {
        changeType: 'Kies een soort wijziging.',
        reason: 'Geef aan waarom de compositie verandert.',
        reasonLength: 'Houd de reden onder 500 tekens.',
        reasonText: 'De reden bevat letters zonder accenten, cijfers en leestekens, en geen dubbel aanhalingsteken.',
        template: 'Deze versie noemt geen template, dus geen formulier kan haar bewerken.',
        unknown: 'Het formulier noemde een veld dat het template niet heeft.',
        composition: 'Deze waarden geven geen geldige compositie. Controleer de velden die je leeg maakte.',
        unplaced:
            'Het formulier kan niet bepalen waar een wijziging in de opgeslagen compositie hoort en heeft niets opgeslagen.',
        unopened: 'Het formulier kan niet alles tonen wat deze versie bevat en heeft niets opgeslagen.',
    } as Record<string, string>,
    refusals: {
        '400': 'Het CDR kon de versie niet lezen.',
        '403': 'Het toegangsbeleid liet u dit niet schrijven. Het kan een soort document voor een rol dichthouden, of een dossier.',
        '409': 'Het CDR heeft een versie die met deze botst.',
        '422': 'Het template weigert de versie: controleer de velden ertegen.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    editComposition: 'Bewerken als nieuwe versie',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    compositionSaved: 'Het CDR heeft de nieuwe versie van de compositie opgeslagen.',
};

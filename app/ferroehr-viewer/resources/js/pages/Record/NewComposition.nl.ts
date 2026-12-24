// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './NewComposition.en';

/** The words of `pages/Record/NewComposition.tsx` in Dutch. */
export const newComposition: typeof en.newComposition = {
    title: 'Nieuwe compositie',
    back: 'Composities',
    template: 'Template',
    pickTemplate: 'Kies een template',
    templateLine: 'Het formulier wordt uit het template opgebouwd.',
    noTemplate: 'Kies een template om het formulier uit op te bouwen.',
    start: 'Starttijd',
    setting: 'Zorgsetting',
    pickSetting: 'Kies een zorgsetting',
    composer: 'Auteur',
    facility: 'Instelling',
    language: 'Taal',
    unknown: 'Niet ingesteld',
    note: 'Velden die het template verplicht stelt, moeten worden ingevuld. Het CDR controleert de compositie tegen het template.',
    commit: 'Compositie vastleggen',
    cancel: 'Annuleren',
    errors: {
        template: 'Kies een template.',
        start: 'Vul de starttijd in.',
        setting: 'Kies een zorgsetting.',
        territory: 'De site noemt geen land (site.territory), dat elke compositie vastlegt.',
        composer: 'Uw account heeft geen naam om als auteur vast te leggen.',
        unknown: 'Het formulier noemde een veld dat het template niet heeft.',
    } as Record<string, string>,
    refusals: {
        '400': 'Het CDR kon de compositie niet lezen.',
        '403': 'Het toegangsbeleid liet u dit niet schrijven. Het kan een soort document voor een rol dichthouden, of een dossier.',
        '409': 'Het CDR bevat een compositie die met deze botst.',
        '422': 'Het template weigert de compositie: controleer de velden ertegen.',
    } as Record<string, string>,
    settings: {
        '225': 'Thuis',
        '227': 'Spoedeisende zorg',
        '228': 'Eerstelijns medische zorg',
        '229': 'Eerstelijns verpleegkundige zorg',
        '230': 'Eerstelijns paramedische zorg',
        '231': 'Verloskundige zorg',
        '232': 'Tweedelijns medische zorg',
        '233': 'Tweedelijns verpleegkundige zorg',
        '234': 'Tweedelijns paramedische zorg',
        '235': 'Complementaire zorg',
        '236': 'Tandheelkundige zorg',
        '237': 'Verpleeghuiszorg',
        '802': 'Geestelijke gezondheidszorg',
        '238': 'Andere zorg',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    newComposition: 'Nieuwe compositie',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    compositionCreated: 'Het CDR heeft de compositie vastgelegd.',
};

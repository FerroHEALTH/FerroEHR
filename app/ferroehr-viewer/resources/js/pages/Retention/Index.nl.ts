// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Index.en';

/** The words of `pages/Retention/Index.tsx` in Dutch. */
export const retention: typeof en.retention = {
    title: 'Bewaartermijnen',
    line: 'Hoe lang het CDR elke soort gegevens bewaart, en wat klaar is voor vernietiging.',
    rulesTitle: 'Regels',
    rulesLine: 'Termijnen in het register',
    rulesDescription: 'Het bewaarregister. De langste passende termijn geldt.',
    dueTitle: 'Klaar voor vernietiging',
    dueLine: "EHR's voorbij hun termijn, zonder blokkade",
    dueDescription:
        "EHR's waarvan de termijn is verstreken en die geen blokkade voor het hele EHR hebben, oudste eerst.",
    jurisdiction: 'Rechtsgebied',
    appliesTo: 'Geldt voor',
    keeps: 'Bewaart',
    countedFrom: 'Gerekend vanaf',
    ground: 'Grondslag',
    patient: 'Patiënt',
    dueSince: 'Verstreken sinds',
    objectsDue: 'Objecten verstreken',
    objectsHeld: 'Objecten geblokkeerd',
    anchors: { last_commit: 'Laatste vastlegging', death: 'Overlijden', majority: 'Meerderjarigheid' },
    kinds: { EHR: 'Heel EHR', COMPOSITION: 'Composities', EHR_STATUS: 'EHR-status', FOLDER: 'Mappen' },
    noCard: 'Geen demografie',
    unlisted: 'Niet in de patiëntenlijst',
    unread: 'Patiënt niet gelezen',
    noRules: 'Het register noemt geen termijn.',
    noneDue: 'Niets is klaar voor vernietiging.',
    records: { one: '{count} EHR', other: "{count} EHR's" },
    more: 'De eerste {count} staan hier; er zijn er meer.',
    disposal:
        'Het CDR vernietigt niets op een timer. Een verstreken dossier vernietigen is een besluit van de verwerkingsverantwoordelijke, uitgevoerd als fysieke verwijdering; de audittrail houdt vast dat het gebeurde.',
    addRule: 'Regel toevoegen',
    addTitle: 'Bewaarregel toevoegen',
    addLine:
        'Een regel zegt hoe lang een soort gegevens bewaard blijft. Hij vervangt een eerdere regel voor dezelfde soort, categorie en hetzelfde rechtsgebied.',
    jurisdictionLine: 'Twee hoofdletters, ISO 3166-1, zoals NL.',
    category: 'Categorie',
    categoryLine: 'Een EHDS-prioriteitscategorie, zoals Medical-Imaging. Leeg geldt voor elk object van de soort.',
    keepsYears: 'Bewaart, in jaren',
    groundLine: 'De wettelijke grondslag van de termijn.',
    add: 'Regel toevoegen',
    cancel: 'Annuleren',
    ruleErrors: {
        jurisdiction: 'Geef twee hoofdletters.',
        category: '',
        years: 'Geef een heel aantal jaren van 1 tot 200.',
        source: 'Geef de wettelijke grondslag, hooguit 500 tekens.',
    },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    retention: 'Bewaartermijnen',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    retentionDeclared: 'Het CDR heeft de bewaarregel toegevoegd.',
};

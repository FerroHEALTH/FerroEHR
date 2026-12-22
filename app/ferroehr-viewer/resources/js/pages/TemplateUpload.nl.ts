// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './TemplateUpload.en';

/** The words of `pages/TemplateUpload.tsx` in Dutch. */
export const templateUpload: typeof en.templateUpload = {
    title: 'Een template uploaden',
    line: 'Voeg een operationele template toe. Composities worden ertegen gevalideerd zodra hij er is.',
    format: 'Formaat',
    file: 'Templatebestand',
    fileLine14: 'Een ADL 1.4 operationele template, .opt',
    fileLine2: 'Een ADL 2 operationele template, .adlt',
    parsed: 'Gelezen',
    unparsed: 'Geen template-id gevonden',
    noId: 'Geen template-id',
    caption: 'De archetypes die de template noemt',
    archetype: 'Archetype dat hij gebruikt',
    here: 'Aanwezig',
    yes: 'Ja',
    no: 'Nee',
    unknown: 'onbekend',
    upload: 'Template uploaden',
    cancel: 'Annuleren',
    how: 'Wat er gebeurt',
    howValidated:
        'Het CDR valideert het bestand en weigert een id die het al heeft. Een template die composities gebruiken kan niet worden vervangen, alleen een nieuwe versie krijgen.',
    howAudited: 'De upload wordt met uw naam vastgelegd in het auditspoor.',
    errors: {
        adl: 'Kies ADL 1.4 of ADL 2.',
        file: 'Kies een templatebestand.',
        unread: 'Het bestand kon niet worden gelezen. Kies het opnieuw.',
        held: 'Het CDR heeft al een template met deze id.',
        refused: 'Het CDR weigerde dit bestand als template van deze release.',
    } as Record<string, string>,
};

export const nav: typeof en.nav = {
    uploadTemplate: 'Uploaden',
};

export const notices: typeof en.notices = {
    templateUploaded: 'Het CDR heeft de template opgeslagen.',
};

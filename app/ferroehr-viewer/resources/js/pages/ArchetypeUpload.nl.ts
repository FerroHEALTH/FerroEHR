// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './ArchetypeUpload.en';

/** The words of `pages/ArchetypeUpload.tsx` in Dutch. */
export const archetypeUpload: typeof en.archetypeUpload = {
    title: 'Een archetype uploaden',
    line: 'Voeg een archetype toe zodat templates het kunnen gebruiken.',
    format: 'Formaat',
    file: 'Archetypebestand',
    fileLine14: 'Een ADL 1.4-archetype, .adl',
    fileLine2: 'Een ADL 2-archetype, .adls',
    parsed: 'Gelezen',
    unparsed: 'Geen archetype-id gevonden',
    noId: 'Geen archetype-id',
    concept: 'Concept',
    lifecycle: 'Levenscyclus',
    parent: 'Specialiseert',
    languages: 'Talen',
    none: 'Geen',
    notStated: 'Niet vermeld',
    replaces: 'Het CDR bevat een archetype met deze id. Deze upload vervangt het.',
    upload: 'Het archetype uploaden',
    cancel: 'Annuleren',
    how: 'Wat er gebeurt',
    how14: 'Het CDR valideert het bestand. Een ADL 1.4-archetype vervangt het opgeslagen archetype met dezelfde id.',
    how2: 'Het CDR valideert het bestand en weigert een ADL 2-id die het al heeft. Upload dan een nieuwe versie.',
    howAudited: 'De upload wordt met uw naam vastgelegd in het auditspoor.',
    errors: {
        adl: 'Kies ADL 1.4 of ADL 2.',
        file: 'Kies een archetypebestand.',
        unread: 'Het bestand kon niet worden gelezen. Kies het opnieuw.',
        held: 'Het CDR bevat al een archetype met deze id.',
        refused: 'Het CDR weigerde dit bestand als archetype van deze release.',
    } as Record<string, string>,
};

export const nav: typeof en.nav = {
    uploadArchetype: 'Uploaden',
};

export const notices: typeof en.notices = {
    archetypeUploaded: 'Het CDR heeft het archetype opgeslagen.',
};

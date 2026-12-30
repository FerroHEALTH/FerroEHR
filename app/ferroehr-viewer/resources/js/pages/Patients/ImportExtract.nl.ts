// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './ImportExtract.en';

/** The words of `pages/Patients/ImportExtract.tsx` in Dutch. */
export const importExtract: typeof en.importExtract = {
    title: 'EHR Extract importeren',
    line: 'Laad een heel dossier uit een ander openEHR-systeem. De viewer kijkt eerst of het CDR het kan opnemen.',
    file: 'EHR Extract-bestand',
    fileLine: 'Eén EXTRACT met een heel EHR, in canonieke JSON of XML.',
    check: 'Controleren',
    importCompositions: { one: '{count} compositieversie importeren', other: '{count} compositieversies importeren' },
    importNothing: 'Importeren',
    cancel: 'Annuleren',
    how: 'Zo verloopt de import',
    held: 'Dit EHR-id kan niet worden gebruikt, of het CDR heeft al een EHR voor deze persoon.',
    steps: {
        choose: 'Kies een bestand',
        chooseLine: 'XML of JSON EHR Extract.',
        check: 'Controleren',
        checkLine: 'Er wordt nog niets vastgelegd.',
        import: 'Importeren',
        importLine:
            'Eén contributie, alles of niets. Het CDR zegt hier of elke compositie aan haar template voldoet. Een compositie die niet voldoet, wordt ook opgeslagen.',
        done: 'Klaar',
        doneLine: 'Het nieuwe dossier opent; de import staat in het auditspoor.',
    },
    checked: {
        title: 'Gecontroleerd voor de import',
        passed: '{passed} van {total} geslaagd',
        compositions: {
            one: 'Het extract bevat {count} compositieversie.',
            other: 'Het extract bevat {count} compositieversies.',
        },
        unread: 'Dit bestand is geen EHR Extract van een heel EHR.',
        caption: 'Wat de controle van het extract vond',
        check: 'Controle',
        result: 'Resultaat',
        pass: 'Geslaagd',
        fail: 'Mislukt',
        unchecked: 'Niet gecontroleerd',
        parses: 'Bestand is een leesbaar EHR Extract',
        notHeld: 'Persoon staat nog niet in dit CDR',
        templates: 'Elke template is geüpload',
        missing: '{template} ontbreekt',
        again: 'Het bestand is gewijzigd. Controleer het opnieuw voor de import.',
    },
    extractErrors: {
        extract: 'Kies een EHR Extract-bestand.',
        format: 'Dit bestand is geen JSON en geen XML.',
        unread: 'Het bestand kon niet worden gelezen. Kies het opnieuw.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    importExtract: 'EHR Extract importeren',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    extractImported: 'Het CDR heeft het EHR Extract geïmporteerd.',
    extractImportedUnchecked:
        'Het CDR heeft het EHR Extract geïmporteerd. Sommige composities erin voldeden niet aan een template of bevatten codes die niemand controleerde.',
};

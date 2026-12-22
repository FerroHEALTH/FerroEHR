// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Review.en';

/** The words of `pages/Access/Review.tsx` in Dutch. */
export const accessReview: typeof en.accessReview = {
    title: 'Toegangslog',
    line: 'Elke toegang tot elk dossier in het CDR, voor de privacyfunctionaris. De patiënt ziet dezelfde regels voor het eigen dossier.',
    caption: 'Toegang tot elk dossier',
    verify: 'Keten controleren',
    intact: 'Het toegangslog is ongeschonden',
    intactLine: 'Elke regel klopt met de keten en met het controlepunt van {date}.',
    damaged: 'Het toegangslog klopt niet',
    damagedLine:
        'Een regel, de keten of het controlepunt van {date} is gewijzigd. De controle van het CDR noemt elk punt.',
    unsealed: 'Het toegangslog heeft geen controlepunt',
    unsealedLine: 'Zonder ondertekend controlepunt is er niets om het log mee te vergelijken.',
    accesses: 'Raadplegingen',
    emergency: 'Spoed',
    emergencyLine: 'Elke vraagt om een beoordeling',
    refused: 'Geweigerd',
    refusedLine: 'Het CDR gaf geen gegevens',
    days: 'Dagen',
    time: 'Tijd',
    patient: 'Patiënt',
    ground: 'Grond',
    kinds: {
        role: 'Rol',
        'treatment relationship': 'Behandelrelatie',
        agreement: 'Overeenkomst',
        consent: 'Toestemming',
        permit: 'Gegevensvergunning',
        justification: 'Gemotiveerd',
        emergency: 'Spoed',
        'subject of care': 'De patiënt',
        representation: 'Vertegenwoordiging',
        'legal obligation': 'Wettelijke verplichting',
    },
    none: 'Geen raadplegingen gevonden.',
    logged: 'Een regel openen en elke zoekopdracht hier worden gelogd.',
};

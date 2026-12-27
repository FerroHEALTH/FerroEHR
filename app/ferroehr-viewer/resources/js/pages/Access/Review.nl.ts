// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Review.en';

/** The words of `pages/Access/Review.tsx` in Dutch. */
export const accessReview: typeof en.accessReview = {
    title: 'Toegangslog',
    line: 'Elke toegang tot elk dossier in het CDR, voor de privacyfunctionaris. De patiënt ziet dezelfde regels voor het eigen dossier.',
    caption: 'Toegang tot elk dossier',
    integrity: 'Het log controleren',
    integrityLine:
        'Een beheerder vergelijkt het log op de server met het nieuwste ondertekende controlepunt, en ondertekent er een nieuw:',
    eraseLine:
        'Eist een wet dat een regel verdwijnt voordat zijn bewaartermijn eindigt, dan wist een beheerder hem daar:',
    accesses: 'Raadplegingen',
    emergency: 'Spoed',
    emergencyLine: 'Toegelaten door een noodgeval',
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

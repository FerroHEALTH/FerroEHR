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
    checkpoint: 'Nieuwste controlepunt',
    checkpointLine: 'Ondertekend op {date}. Het dekt het log tot en met regel {sequence}.',
    noCheckpoint: 'Het log heeft nog geen ondertekend controlepunt.',
    sign: 'Controlepunt ondertekenen',
    signRefused: {
        404: 'Het log is leeg.',
        409: 'Het CDR heeft geen sleutel om mee te ondertekenen, of houdt geen toegangslog bij.',
    },
    erase: 'Wissen',
    eraseEntry: 'De regel van {date} wissen',
    eraseTitle: 'Deze regel wissen?',
    eraseLine:
        'Alleen als een wet dit eist voordat de bewaartermijn van de regel eindigt. De regel van {date} door {who} verdwijnt voorgoed. Het log bewaart wanneer hij is vastgelegd, wanneer hij is verwijderd en de grond.',
    eraseConfirm: 'Regel wissen',
    law: 'Wet',
    lawLine: 'De European Legislation Identifier, zoals http://data.europa.eu/eli/reg/2016/679/oj.',
    lawError: 'Noem de wet, zonder spaties.',
    provision: 'Bepaling',
    provisionLine: 'De code binnen de wet, zoals art_17.par_1.pnt_e.',
    provisionError: 'Noem de bepaling, zonder spaties.',
    words: 'Grond in woorden',
    wordsLine: 'Het log toont deze woorden, dus noem geen patiënt.',
    wordsError: 'Geef de grond in hoogstens 500 tekens.',
    uidError: 'De regel is niet genoemd. Sluit dit en kies hem opnieuw.',
    eraseRefused: {
        404: 'Het log heeft deze regel niet.',
        409: 'De regel is al verwijderd, of het CDR houdt geen toegangslog bij.',
    },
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

export const notices: typeof en.notices = {
    checkpointSigned: 'Het CDR heeft een controlepunt van het toegangslog ondertekend.',
    entryErased: 'Het CDR heeft de regel gewist.',
};

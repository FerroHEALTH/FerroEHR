// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Refused.en';

/** The words of `pages/Record/Refused.tsx` in Dutch. */
export const refused: typeof en.refused = {
    title: 'U mag dit dossier niet lezen',
    line: 'Het CDR weigerde de inzage, dus hier staat niets uit het dossier. Dat betekent niet dat het dossier leeg is.',
    code: 'Weigering: {code}',
    reasons: {
        'refused-no-care-relationship': 'U hebt geen behandelrelatie met deze patiënt.',
        'refused-reason-missing': 'Het toegangsbeleid vraagt waarom u dit dossier opent.',
        'refused-purpose-missing':
            'Het toegangsbeleid vraagt om een doel van gebruik, en dat is niet opgegeven. Kies er een bij uw voorkeuren, of vraag uw beheerder er een voor deze viewer in te stellen.',
        'refused-outside-episode': 'Het dossier valt buiten de zorgepisodes die u bereikt.',
        'refused-consent-required': 'Het dossier vraagt om toestemming, en die geldt niet voor u.',
        'processing-restricted': 'De verwerking van dit dossier is beperkt (AVG art. 18).',
    },
    back: 'Terug naar de patiëntenlijst',
    formTitle: 'Dit dossier openen met een reden',
    offerLine:
        'Geef een doel en een reden om het voor zorg te openen. Dat geldt 15 minuten en alleen voor dit dossier, en de patiënt leest uw reden in het toegangslog.',
    unavailable: 'Het CDR neemt hier geen reden aan, dus zo kunt u het dossier niet openen.',
    tried: 'Het toegangsbeleid liet het doel en de reden die u gaf niet toe.',
    purpose: 'Doel van gebruik',
    purposeError: 'Kies een doel dat het CDR aanneemt.',
    purposes: {
        TREAT: 'Behandeling',
        ETREAT: 'Spoedbehandeling',
        CAREMGT: 'Zorgmanagement',
        COC: 'Coördinatie van zorg',
        BTG: 'Noodtoegang',
    },
    reason: 'Uw reden',
    reasonLine: '1 tot {most} tekens. De patiënt leest dit.',
    reasonCount: '{count} van {most} tekens',
    reasonError: 'Geef uw reden in 1 tot {most} tekens, op één regel.',
    open: '15 minuten openen',
    accessLog: 'Toegangslog lezen',
    cancel: 'Annuleren',
};

/** What the shell says once after a write of this page, in Dutch. */
export const notices: typeof en.notices = {
    justificationEnded: 'U sloot het dossier dat u met een reden opende.',
};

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
        'refused-purpose-missing': 'Het toegangsbeleid vraagt om een doel van gebruik, en dat is niet opgegeven.',
        'refused-outside-episode': 'Het dossier valt buiten de zorgepisodes die u bereikt.',
        'refused-consent-required': 'Het dossier vraagt om toestemming, en die geldt niet voor u.',
        'processing-restricted': 'De verwerking van dit dossier is beperkt (AVG art. 18).',
    },
    back: 'Terug naar de patiëntenlijst',
};

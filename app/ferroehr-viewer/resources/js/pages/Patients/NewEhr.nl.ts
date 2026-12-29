// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './NewEhr.en';

/** The words of `pages/Patients/NewEhr.tsx` in Dutch. */
export const newEhr: typeof en.newEhr = {
    title: 'Nieuw EHR',
    line: 'Maak een EHR voor een persoon. Laat de persoon leeg voor een EHR zonder persoon.',
    namespace: 'Namespace van de persoon',
    namespaceLine: 'De uitgever van het persoonsnummer, zoals het patiëntnummer van het ziekenhuis.',
    subject: 'Persoonsnummer',
    subjectPlaceholder: 'Patiëntnummer',
    subjectLine: 'Na opslaan gemaskeerd getoond. Het CDR weigert een tweede EHR voor dezelfde persoon met 409.',
    ehrId: 'EHR-id (optioneel)',
    ehrIdPlaceholder: 'Laat het CDR een UUID kiezen',
    ehrIdError: 'Een EHR-id is een UUID, zoals 7d44b88c-4199-4bad-97dc-d78268e01398.',
    status: 'Status',
    queryable: 'Doorzoekbaar',
    queryableLine: 'Het dossier verschijnt in AQL-resultaten en cohorten.',
    modifiable: 'Wijzigbaar',
    modifiableLine: 'Nieuwe composities kunnen worden vastgelegd.',
    create: 'EHR maken',
    cancel: 'Annuleren',
    subjectErrors: {
        both: 'Geef zowel de namespace als het persoonsnummer, of geen van beide.',
        held: 'Het CDR heeft al een EHR voor deze persoon, of dit EHR-id kan niet worden gebruikt.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    newEhr: 'Nieuw EHR',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    ehrCreated: 'Het CDR heeft het EHR gemaakt.',
};

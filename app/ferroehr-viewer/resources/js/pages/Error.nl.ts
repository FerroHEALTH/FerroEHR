// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Error.en';

/** The words of `pages/Error.tsx` in Dutch. */
export const error: typeof en.error = {
    forbidden: 'U hebt geen toegang tot deze pagina',
    forbiddenLine: 'Het CDR geeft uw account geen toegang tot deze pagina. Vraag een beheerder om toegang.',
    neededRole: 'Voor deze pagina is de rol {role} nodig. {held} Vraag een beheerder om toegang.',
    held: 'Uw rollen: {roles}.',
    noRole: 'U hebt geen rol.',
    help: 'Hulp',
    notFound: 'Deze pagina bestaat niet',
    notFoundLine: 'Het adres klopt misschien niet, of de pagina is verplaatst.',
    unavailable: 'Het CDR is niet beschikbaar',
    unavailableLine: 'De viewer kon het CDR niet bereiken. Probeer het zo opnieuw.',
    back: 'Terug naar het overzicht',
};

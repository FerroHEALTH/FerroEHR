// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './CareRelationship.en';

/** The words of `pages/Record/CareRelationship.tsx` in Dutch. */
export const careRelationship: typeof en.careRelationship = {
    title: 'Zorgrelatie',
    back: 'Alle zorgrelaties',
    none: 'Geen',
    created: 'Toegevoegd',
    thisCarer: 'Deze zorgverlener',
    change: 'Wijzigen…',
    changeTitle: 'Zorgrelatie wijzigen',
    changeLine: 'Bewaart een nieuwe versie. Wat u niet wijzigt, blijft zoals het is.',
    save: 'Opslaan',
    kept: 'Opgeslagen als {value}. Dit blijft zo tenzij u iets anders kiest.',
    end: 'Beëindigen…',
    endTitle: 'Deze zorgrelatie beëindigen?',
    endLine:
        '{carer} verliest vanaf nu de toegang die deze relatie geeft. Staat het toegangsbeleid tijd na het einde toe, dan loopt die tijd nog door.',
    endConfirm: 'Relatie beëindigen',
    remove: 'Verwijderen…',
    removeLine: 'Per ongeluk vastgelegd? Verwijder de relatie. Beëindig haar als de zorg is afgerond.',
    removeTitle: 'Deze zorgrelatie verwijderen?',
    removeConfirmLine:
        'Alleen voor een relatie die per ongeluk is vastgelegd. {carer} verliest direct de toegang die zij geeft. Het CDR bewaart de eerdere versies.',
    removeConfirm: 'Relatie verwijderen',
    stale: 'Er is een nieuwere versie bewaard sinds deze pagina openging. Open de relatie opnieuw.',
    notBegun: 'Deze relatie is nog niet begonnen en kan dus niet eindigen. Wijzig de periode of verwijder haar.',
    outOfUse: 'Deze relatie is opgeslagen als inactief of afgebroken en wordt daarom hier niet gewijzigd.',
    endRefused:
        'Het toegangsbeleid accepteerde dit einde niet, dus de zorgverlener heeft nog toegang. Verwijder de relatie om de toegang nu te stoppen.',
    errors: {
        roleMissing: 'Deze relatie bevat geen zorgrol om te vervangen.',
    } as Record<string, string>,
    refusals: {
        '403': 'Met uw rol mag u deze zorgrelatie niet wijzigen.',
        '422': 'Het toegangsbeleid accepteert deze rol of periode niet.',
    } as Record<string, string>,
};

/** The page's name in the breadcrumbs. */
export const nav: typeof en.nav = {
    careRelationship: 'Zorgrelatie',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    careChanged: 'Het CDR heeft de zorgrelatie bewaard.',
    careEnded: 'De zorgrelatie is beëindigd.',
    careRemoved: 'Het CDR heeft de zorgrelatie verwijderd.',
};

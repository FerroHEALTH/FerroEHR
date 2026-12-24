// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Status.en';

/** The words of `pages/Record/Status.tsx` in Dutch. */
export const ehrStatus: typeof en.ehrStatus = {
    tab: 'Status',
    title: 'EHR-status',
    edit: 'Status wijzigen',
    sheetTitle: 'EHR-status wijzigen',
    versionLine: 'Versie {number}, {date}, {committer}',
    queryable: 'Doorzoekbaar',
    queryableLine: 'Het dossier verschijnt in AQL-resultaten en cohorten.',
    modifiable: 'Wijzigbaar',
    modifiableLine: 'Nieuwe composities en versies kunnen worden vastgelegd.',
    subject: 'Persoon',
    subjectUnread: 'er is er een, maar u mag die hier niet lezen',
    ehrId: 'EHR-id',
    created: 'Aangemaakt',
    systemId: 'Systeem',
    otherDetails: 'Overige gegevens',
    none: 'Geen',
    yes: 'Ja',
    no: 'Nee',
    versions: 'Versies',
    version: 'Versie',
    committed: 'Vastgelegd',
    committer: 'Vastgelegd door',
    change: 'Wijziging',
    saves: 'Wordt opgeslagen als versie {next}, in plaats van versie {current}.',
    savesNew: 'Wordt opgeslagen als nieuwe versie.',
    namespace: 'Naamruimte van de persoon',
    subjectId: 'Persoonsnummer',
    subjectKept: 'Laat leeg om het opgeslagen nummer te houden',
    subjectLine: 'Het CDR bewaart het zonder het te lezen.',
    reason: 'Reden van de wijziging',
    save: 'Opslaan',
    cancel: 'Annuleren',
    stale: 'Iemand heeft een nieuwere versie opgeslagen sinds dit paneel openging. Sluit het en open het opnieuw.',
    subjectErrors: {
        both: 'Geef de naamruimte samen met een persoonsnummer.',
    } as Record<string, string>,
    reasonErrors: {
        reason: 'Geef aan waarom de status verandert.',
        reasonLength: 'Houd de reden onder 500 tekens.',
        reasonText: 'De reden bevat letters zonder accenten, cijfers en leestekens, en geen dubbel aanhalingsteken.',
    } as Record<string, string>,
    changes: {
        creation: 'Aangemaakt met het EHR',
        amendment: 'Correctie',
        modification: 'Wijziging',
        synthesis: 'Samenvoeging',
        deleted: 'Verwijderd',
        attestation: 'Bevestiging',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    status: 'Status',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    statusSaved: 'Het CDR heeft de nieuwe versie van de EHR-status opgeslagen.',
};

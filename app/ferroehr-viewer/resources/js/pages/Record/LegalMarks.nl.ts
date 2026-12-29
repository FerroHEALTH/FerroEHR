// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './LegalMarks.en';

/** The words of `pages/Record/LegalMarks.tsx` in Dutch. */
export const legalMarks: typeof en.legalMarks = {
    tab: 'Juridisch',
    title: 'Juridische markeringen',
    line: 'De vier markeringen die de wet een bewaarplaats naast de inhoud laat bijhouden. Elke wijziging wacht op een bevestiging.',
    restriction: 'Beperking van de verwerking',
    restrictionLine: 'AVG art. 18. Elk verzoek, nieuwste eerst; een opheffing bewaart het verzoek.',
    restrictionCaption: 'Beperkingen van de verwerking van dit dossier',
    place: 'Een beperking instellen',
    ground: 'Grond',
    covers: 'Betreft',
    placed: 'Ingesteld',
    lifted: 'Opgeheven',
    open: 'Loopt',
    whole: 'Heel het EHR',
    unnamed: 'Een compositie waarvan de naam niet is gelezen',
    noRestriction: 'Voor dit dossier is nooit een beperking gevraagd.',
    grounds: {
        'gdpr-18-1-a': 'Juistheid betwist door de persoon',
        'gdpr-18-1-b': 'Verwerking onrechtmatig, persoon vroeg om beperking',
        'gdpr-18-1-c': 'Niet meer nodig, bewaard voor een rechtsvordering',
        'gdpr-18-1-d': 'Bezwaar in afwachting van toetsing',
        national: 'Een nationale regel',
    } as Record<string, string>,
    lift: 'Opheffen',
    liftTitle: 'De beperking opheffen',
    liftLine: 'AVG art. 18, lid 3. Licht de persoon in voordat u haar opheft. Het register bewaart het verzoek.',
    liftConfirm: 'Beperking opheffen',
    placeTitle: 'Een beperking van de verwerking instellen',
    placeLine:
        'AVG art. 18. Zolang zij geldt, worden de gegevens bewaard maar niet gebruikt, behalve voor de persoon of een rechtsvordering.',
    placeConfirm: 'Beperking instellen',
    groundError: 'Kies de grond van de beperking.',
    note: 'Notitie',
    noted: 'Notitie vastgelegd',
    noteError: 'Schrijf de notitie in hoogstens 500 tekens.',
    objection: 'Bezwaar tegen verwerking voor onderzoek',
    objectionLine: 'AVG art. 21, lid 6.',
    record: 'Een bezwaar vastleggen',
    objectionState: 'Bezwaar',
    stands: 'Geldt',
    none: 'Geen',
    objected: 'Bezwaar gemaakt',
    override: 'Doorbreking in het algemeen belang',
    objectTitle: 'Een bezwaar tegen verwerking voor onderzoek vastleggen',
    objectLine:
        'AVG art. 21, lid 6. Het dossier verdwijnt vanaf de volgende run uit onderzoekscohorten en gepseudonimiseerde exports.',
    objectConfirm: 'Bezwaar vastleggen',
    delay: 'Uitgestelde inzage',
    delayLine:
        'EHDS art. 3, lid 3. Composities die voor de persoon worden achtergehouden tot een zorgverlener ze vrijgeeft.',
    delayCaption: 'Composities die voor de persoon worden achtergehouden',
    holdOne: 'Een compositie achterhouden',
    composition: 'Compositie',
    start: 'Begin van de compositie',
    objectId: 'Compositie-id',
    heldSince: 'Achtergehouden sinds',
    openFirst: 'De naam is hier niet bekend. Open haar eerst om te zien waar dit over gaat.',
    openComposition: 'De compositie openen',
    basis: 'Grond',
    ends: 'Eindigt',
    release: 'Vrijgeven',
    releaseOpen: 'Vrijgeven…',
    released: 'Vrijgegeven {date}',
    byCategory: 'Achtergehouden door haar categorie',
    holdEnded: 'Afgelopen',
    choicesUnread: 'Het CDR gaf geen lijst van composities ({status}), dus er is er nu geen te kiezen.',
    choicesUnreadPlain: 'Het CDR gaf geen lijst van composities, dus er is er nu geen te kiezen.',
    choicesCapped: 'Alleen de nieuwste {count} composities van dit dossier zijn hier te kiezen.',
    noChoices: 'U kunt in dit dossier geen compositie lezen, dus er is er geen om achter te houden.',
    choicesArchived:
        'Dit dossier is gearchiveerd: zijn composities staan niet in een lijst, dus er is er hier geen te kiezen.',
    noDelay: 'Er wordt geen compositie voor de persoon achtergehouden.',
    releaseTitle: 'De compositie vrijgeven aan de persoon',
    releaseLine: 'EHDS art. 3, lid 3. Geef haar vrij zodra een zorgverlener haar aan de persoon heeft uitgelegd.',
    releaseConfirm: 'Compositie vrijgeven',
    retention: 'Bewaren',
    retentionLine:
        'Het rechtsgebied, het ankerpunt en de blokkades die bepalen wanneer dit dossier mag worden vernietigd.',
    jurisdiction: 'Rechtsgebied',
    anchor: 'Ankerpunt',
    noAnchor: 'Niet vastgelegd',
    ehrHold: 'Blokkade op heel het EHR',
    objectsHeld: 'Geblokkeerde objecten',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    legalMarks: 'Juridische markeringen',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    compositionHeld: 'Het CDR houdt de compositie achter voor de persoon.',
    compositionReleased: 'Het CDR heeft de compositie vrijgegeven aan de persoon.',
    objectionRecorded: 'Het CDR heeft het bezwaar vastgelegd.',
    restrictionLifted: 'Het CDR heeft de beperking opgeheven.',
    restrictionPlaced: 'Het CDR heeft de beperking ingesteld.',
};

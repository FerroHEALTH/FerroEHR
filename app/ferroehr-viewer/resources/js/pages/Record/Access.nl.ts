// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Access.en';

/** The words of `pages/Record/Access.tsx` and `pages/Record/AccessEdit.tsx` in Dutch. */
export const access: typeof en.access = {
    tab: 'Toegang',
    title: 'Toegang',
    line: 'De toestemmingen, bezwaren, beperkingen en aanvaarde richtlijnen van de persoon (EHR_ACCESS, EHDS art. 8). Een beheerder legt nieuwe instellingen vast op aanwijzing van de persoon.',
    directives: 'Richtlijnen',
    versionLine: 'Versie {number}, {date}, {committer}',
    defaultLine: 'Waar geen richtlijn geldt: {default}',
    defaults: {
        open: 'open voor wie de andere lagen toelaten',
        restricted: 'alleen voor wie een toestemming, een poortwachter of een zorgrelatie noemt',
        consent_required: 'alleen voor wie een toestemming noemt',
    } as Record<string, string>,
    directive: 'Richtlijn',
    kind: 'Soort',
    effect: 'Gevolg',
    covers: 'Omvat',
    names: 'Noemt',
    period: 'Periode',
    emergency: 'Spoed',
    kinds: {
        consent: 'Toestemming',
        restriction: 'Beperking',
        opt_out: 'Bezwaar',
        delegation: 'Machtiging',
        controller_rule: 'Regel van de verwerkingsverantwoordelijke',
        exclusion: 'Uitsluiting',
    } as Record<string, string>,
    effects: { permit: 'Toestaan', deny: 'Weigeren' } as Record<string, string>,
    wholeRecord: 'Hele dossier',
    everyone: 'Iedereen die zij bindt',
    facets: {
        templates: 'Templates',
        archetypes: 'Archetypes',
        categories: 'Categorieën',
        sensitivities: 'Gevoeligheden',
        confidentialities: 'Vertrouwelijkheid',
        objects: 'Genoemde objecten',
        episodes: 'Episodes',
        party: 'Een genoemde partij',
        role: 'Rol',
        relationship: 'Relatie',
        care_roles: 'Zorgrollen',
        care_path: 'Zorgweg',
        organisation_type: 'Soort organisatie',
        caller_kind: 'Soort aanvrager',
    } as Record<string, string>,
    purposes: 'Voor {purposes}',
    from: 'Vanaf {from}',
    span: '{from} tot {until}',
    always: 'Altijd',
    overrides: 'Gaat voor',
    holds: 'Blijft gelden',
    notApplicable: 'Niet van toepassing',
    caption: 'De richtlijnen van dit dossier',
    none: 'Dit dossier heeft geen richtlijnen.',
    otherScheme: 'De instellingen volgen het schema {scheme}, dat de viewer niet leest.',
    noSettings: 'Dit dossier heeft geen toegangsinstellingen.',
    edit: 'Instellingen wijzigen',
    editTitle: 'Nieuwe toegangsinstellingen vastleggen',
    editLine: 'Leg de instructie van de persoon vast. De nieuwe instellingen gelden vanaf het volgende verzoek.',
    nameOf: 'Naam van richtlijn {number}',
    emergencyOf: 'Een noodgeval gaat voor richtlijn {number}',
    remove: 'Verwijderen',
    removeOf: 'Richtlijn {number} verwijderen',
    addDirective: 'Richtlijn toevoegen',
    addTitle: 'Richtlijn toevoegen',
    addLine: 'De richtlijn dekt het hele dossier en bindt iedereen.',
    name: 'Naam',
    fromDay: 'Van',
    untilDay: 'Tot en met',
    emergencyOverrides: 'Een noodgeval gaat voor',
    add: 'Toevoegen',
    note: 'Notitie',
    commit: 'Versie {number} vastleggen',
    commitNew: 'Vastleggen',
    cancel: 'Annuleren',
    stale: 'Iemand heeft nieuwere instellingen vastgelegd sinds deze pagina openging. Open haar opnieuw.',
    schemeError: 'De instellingen volgen een schema dat de viewer niet wijzigt.',
    lifecycleError:
        'Deze instellingen zijn inactief of afgebroken, en dit formulier kan ze niet weer in gebruik nemen.',
    directiveErrors: {
        name: 'Geef elke richtlijn een naam.',
        kind: 'Kies een toestemming, beperking, opt-out of delegatie.',
        effect: 'Een beperking en een opt-out weigeren.',
        period: 'De periode eindigt voordat ze begint.',
        kept: 'Een richtlijn is gewijzigd sinds deze pagina openging. Open haar opnieuw.',
    } as Record<string, string>,
    reasonErrors: {
        reason: 'Zeg waarom de instellingen veranderen.',
        reasonLength: 'Houd de notitie onder 500 tekens.',
        reasonText: 'De notitie bevat letters zonder accenten, cijfers en leestekens, en geen dubbel aanhalingsteken.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    access: 'Toegang',
    accessEdit: 'Toegangsinstellingen wijzigen',
};

/** What the shell says once after a write of this page. */
export const notices: typeof en.notices = {
    accessSaved: 'Het CDR heeft de nieuwe versie van de toegangsinstellingen opgeslagen.',
};

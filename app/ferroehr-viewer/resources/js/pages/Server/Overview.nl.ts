// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Overview.en';

/** The words of `pages/Server/Overview.tsx` in Dutch. */
export const server: typeof en.server = {
    title: 'Server',
    line: 'De staat, het profiel en de build van het CDR, zoals het om {time} antwoordde. Vereist de ADMIN-rol.',
    lineUnread: 'De staat, het profiel en de build van het CDR. Vereist de ADMIN-rol.',
    safeguards: 'Productiewaarborgen',
    open: (n: number) => `${String(n)} open`,
    safeguard: 'Waarborg',
    state: 'Staat',
    acceptedBy: 'Geaccepteerd door',
    inConfiguration: 'De configuratie',
    standings: { open: 'Open', accepted: 'Geaccepteerd', closed: 'Gesloten' } as Record<string, string>,
    names: {
        migrate_on_runtime_credential: 'Een aparte databaseaccount voor het schema',
        open_subject_namespace: 'Een naamruimte voor pseudoniemen van personen',
        audit_off: 'Een duurzaam auditspoor',
        no_category_map: 'Een indeling van auditcategorieën',
        shared_cluster: 'Een eigen databasecluster per domein',
        shared_credential: 'Een eigen databaseaccount per domein',
        open_ehr_access_default: 'EPD-toegang standaard gesloten',
        auth_off: 'Authenticatie',
        rbac_off: 'Toegang op basis van rollen',
        plaintext_listener: 'TLS op de listener',
        plaintext_audit_feed: 'TLS op de auditfeed',
        plaintext_object_store: 'TLS naar de objectopslag',
        unverified_database: 'Een geverifieerde databaseverbinding',
        merges_not_followed: 'De samenvoegingen van de patiëntenindex',
        withdrawals_not_kept: 'Het journaal van intrekkingen',
    } as Record<string, string>,
    status: 'Status',
    profile: 'Profiel',
    profiles: { sandbox: 'Sandbox', production: 'Productie' } as Record<string, string>,
    readiness: 'Gereedheid',
    states: { up: 'In bedrijf', degraded: 'Verminderd', down: 'Uit' } as Record<string, string>,
    /** The readiness of the CDR as a whole, one word for one state on every page. */
    readinessStates: { up: 'Gereed', degraded: 'Gereed, verminderd', down: 'Niet gereed' } as Record<string, string>,
    phases: { booting: 'Start op', serving: 'Bedient', draining: 'Rondt af' } as Record<string, string>,
    restApi: 'REST API',
    components: 'Onderdelen',
    noComponents: 'Het CDR meldt geen onderdelen.',
    build: 'Build en licentie',
    version: 'Versie',
    commit: 'Git-commit',
    built: 'Gebouwd',
    builtWith: '{date}, {rustc}',
    specProfile: 'Specificatieprofiel',
    specs: 'openEHR RM {rm}, ITS-REST {rest}, AQL {aql}',
    licence: 'Licentie',
    noLicence: 'Geen licentiebestand, BUSL-1.1-voorwaarden',
    licensed: '{use}, {licensee}, tot {date}',
    support: 'Ondersteuningsperiode',
    supports: {
        supported: 'Fixes tot {date}',
        ended: 'Fixes gestopt {date}',
        unreleased: 'Geen release',
    } as Record<string, string>,
};

/** The page's names in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    server: 'Server',
    serverOverview: 'Overzicht',
};

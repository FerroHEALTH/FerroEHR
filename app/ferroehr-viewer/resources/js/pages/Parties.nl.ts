// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Parties.en';

/** The words of `pages/Parties.tsx` in Dutch. */
export const parties: typeof en.parties = {
    title: 'Partijen',
    newParty: 'Nieuwe partij',
    line: 'De demografische partijen in het CDR: personen, organisaties, groepen, rollen en agenten. Elke inzage wordt gelogd.',
    search: 'Zoek op naam of identificatie',
    caption: 'De partijen van het CDR, nieuwste eerst',
    party: 'Partij',
    kind: 'Soort',
    identifier: 'Identificatie',
    roles: 'Rollen',
    relationships: 'Relaties',
    clearFilter: 'Filter wissen',
    kinds: {
        PERSON: 'Persoon',
        ORGANISATION: 'Organisatie',
        GROUP: 'Groep',
        AGENT: 'Agent',
        ROLE: 'Rol',
    } as Record<string, string>,
    open: 'Partij openen',
    unnamed: 'Geen eigen naam',
    grant: 'Machtiging',
    of: 'van',
    holderHidden: 'Je mag niet zien van wie deze is.',
    archived: 'Gearchiveerd',
    identifierLabel: 'de identificatie van {name}',
    revealRefused: 'Het CDR gaf de identificatie niet vrij.',
    grants: {
        commit_composition: 'Documenten opslaan',
        compose_for: 'Iemand anders als auteur noemen',
        import_ehr: 'Een dossier importeren',
        import_ehr_extract: 'Een deel van een dossier importeren',
        export_ehr_extract: 'Een deel van een dossier exporteren',
        federated_person_access: 'Toegang voor de medewerkers van een partner',
        federated_organisation_access: 'Toegang voor een partnerorganisatie',
        read_subject_audit: 'Inzien wie een dossier opende',
        access_service: 'Optreden als toegangsdienst',
        data_origin: 'Bron van gegevens zijn',
        read_change_feed: 'De wijzigingenstroom lezen',
        scim_provision: 'Gebruikersaccounts beheren',
        hold_roles: 'Werken met rollen',
        hold_scopes: 'Werken met toegangsrechten',
        create_at_login: 'Een persoon aanmaken bij de eerste aanmelding',
        query_system_wide: 'Alle dossiers bevragen',
        access_demographic: 'De partijen inzien',
        write_care_relationship: 'Zorgrelaties vastleggen',
        write_representation: 'Vertegenwoordigingen vastleggen',
        write_access_policy: 'Het toegangsbeleid vastleggen',
    } as Record<string, string>,
    none: 'Het CDR bevat nog geen partij.',
    noMatch: 'Geen partij past bij deze zoekopdracht.',
    count: { one: '{count} partij', other: '{count} partijen' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    parties: 'Partijen',
};

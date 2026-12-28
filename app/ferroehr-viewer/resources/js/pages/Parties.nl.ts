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
    relationshipsFailed: 'De relaties konden niet worden geteld ({status}).',
    relationshipsLine: 'Niet meegeteld: zorgrelaties, en relaties die alleen een andere partij vastlegt.',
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
    scopes: 'Wat het toestaat',
    of: 'van',
    holderHidden: 'Je mag niet zien van wie deze is.',
    identifierLabel: 'de identificatie van {name}',
    revealRefused: 'Het CDR gaf de identificatie niet vrij.',
    grants: {
        commit_composition: 'Recht om documenten op te slaan',
        compose_for: 'Recht om een collega als auteur te noemen',
        import_ehr: 'Recht om dossiers te importeren',
        import_ehr_extract: 'Recht om delen van dossiers te importeren',
        export_ehr_extract: 'Recht om delen van dossiers te exporteren',
        federated_person_access: 'Toegang voor de medewerkers van een partner',
        federated_organisation_access: 'Toegang voor een partnerorganisatie',
        read_subject_audit: 'Recht om te zien wie een dossier opende',
        access_service: 'Toegang tot dossiers tenzij de patiënt bezwaar maakt',
        data_origin: 'Geregistreerde bron van gegevens',
        read_change_feed: 'Recht om elke wijziging te ontvangen',
        scim_provision: 'Recht om gebruikersaccounts te beheren',
        hold_roles: 'Rollen bij het aanmelden',
        hold_scopes: 'Rechten bij het aanmelden',
        create_at_login: 'Nieuwe mensen bij hun eerste aanmelding',
        query_system_wide: 'Recht om in alle dossiers te zoeken',
        access_demographic: 'Recht om personen en organisaties te zien',
        write_care_relationship: 'Recht om vast te leggen wie een patiënt behandelt',
        write_representation: 'Recht om vast te leggen wie een patiënt vertegenwoordigt',
        write_access_policy: 'Recht om de toegangsregels te wijzigen',
    } as Record<string, string>,
    none: 'Het CDR bevat nog geen partij.',
    noMatch: 'Geen partij past bij deze zoekopdracht.',
    count: { one: '{count} partij', other: '{count} partijen' },
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    parties: 'Partijen',
};

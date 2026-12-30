// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/PartyForm.tsx` in English. */
export const partyForm = {
    title: 'New party',
    line: 'Add a person, organisation, group, role or agent to the demographic store.',
    editTitle: 'Edit {name}',
    editLine: 'Saves as version {version}. The earlier version stays readable.',
    kind: 'Kind',
    name: 'Name',
    namePlaceholder: 'Name',
    type: 'Type',
    typePlaceholder: 'Care unit, team, laboratory',
    issuer: 'Identifier namespace',
    issuerPlaceholder: 'acme.unit',
    identifier: 'Identifier',
    identifierPlaceholder: 'W5',
    identifierKept: 'Leave it empty to keep the stored identifier.',
    fixed: 'This party holds it in a form this page cannot change, so it stays as it is.',
    address: 'Address',
    addressPlaceholder: 'Building, floor',
    partOf: 'Part of',
    performer: 'Performed by',
    searchPartOf: 'Search an organisation by name or identifier',
    searchPerformer: 'Search who performs it by name or identifier',
    unnamed: 'No name',
    create: 'Create party',
    save: 'Save version {version}',
    cancel: 'Cancel',
    refusedParts: 'Values the template does not allow',
    refusedPartsLine: 'The CDR can refuse every save of this party while one of these stays. Pick another value.',
    keepValue: 'Keep {value}',
    clearValue: 'Leave it out',
    noOffer: 'The template offers no other value and the party cannot do without it.',
    places: 'The CDR refuses the party at:',
    errors: {
        refused: 'The CDR refuses this value.',
        refusedPart: 'The template does not allow this choice.',
        name: 'Give the party a name.',
        nameLength: 'A name holds at most 200 characters.',
        kind: 'Choose the kind of party.',
        fixed: 'This page cannot change it for this party.',
        partOf: 'Choose the party from what a search finds.',
        performer: 'A role names who performs it.',
        version: 'Reload the form to edit the latest version.',
        stale: 'A newer version was saved since you opened the form. Reload it to edit that version.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    editParty: 'Edit',
    newParty: 'New party',
};

/** What the shell says once after a write of this page. */
export const notices = {
    partOfRefused: 'The CDR created the party but refused its part of. Choose it again here.',
    partyCreated: 'The CDR created the party.',
    partySaved: 'The CDR saved the new version of the party.',
};

declare module '@/lang/compose' {
    interface PageMessages {
        partyForm: typeof partyForm;
    }
    interface PageNav {
        editParty: string;
        newParty: string;
    }
}

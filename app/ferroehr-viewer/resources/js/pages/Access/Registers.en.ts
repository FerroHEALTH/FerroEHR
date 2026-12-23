// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

/** The words of `pages/Access/Registers.tsx` in English. */
export const registers = {
    registersTitle: 'Registers',
    registersLine: 'Where the access policy reads who is a professional, a unit or a device.',
    registersCaption: 'The registers of the access policy',
    register: 'Register',
    source: 'Source',
    entries: 'Entries',
    changed: 'Last change',
    state: 'State',
    live: 'Live',
    never: 'Never',
    registers: {
        professionals: 'Professionals',
        careUnits: 'Care units',
        agents: 'Devices and agents',
    } as Record<string, string>,
    sources: {
        professionals: 'Persons who perform a role',
        careUnits: 'Parties of kind Group',
        agents: 'Parties of kind Agent',
    } as Record<string, string>,
    registersNote: 'Each register is read live from the CDR’s parties, so it changes the moment a party is committed.',
    openParties: 'Open Parties',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav = {
    registers: 'Registers',
};

declare module '@/lang/compose' {
    interface PageMessages {
        registers: typeof registers;
    }
    interface PageNav {
        registers: string;
    }
}

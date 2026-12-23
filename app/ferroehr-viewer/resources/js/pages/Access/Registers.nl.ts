// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Registers.en';

/** The words of `pages/Access/Registers.tsx` in Dutch. */
export const registers: typeof en.registers = {
    registersTitle: 'Registers',
    registersLine: 'Waar het toegangsbeleid leest wie een zorgverlener, een eenheid of een apparaat is.',
    registersCaption: 'De registers van het toegangsbeleid',
    register: 'Register',
    source: 'Bron',
    entries: 'Vermeldingen',
    changed: 'Laatste wijziging',
    state: 'Status',
    live: 'Live',
    never: 'Nooit',
    registers: {
        professionals: 'Zorgverleners',
        careUnits: 'Zorgeenheden',
        agents: 'Apparaten en agenten',
    } as Record<string, string>,
    sources: {
        professionals: 'Personen die een rol vervullen',
        careUnits: 'Partijen van het soort Groep',
        agents: 'Partijen van het soort Agent',
    } as Record<string, string>,
    registersNote:
        'Elk register wordt live uit de partijen van het CDR gelezen, dus het verandert zodra een partij wordt vastgelegd.',
    openParties: 'Partijen openen',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    registers: 'Registers',
};

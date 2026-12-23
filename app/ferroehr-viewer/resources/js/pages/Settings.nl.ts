// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Settings.en';

/** The words of `pages/Settings.tsx` in Dutch. */
export const settings: typeof en.settings = {
    title: 'Instellingen',
    line: 'De instellingen waarmee het CDR draait, per sectie. Geheimen zijn afgeschermd.',
    fromFile: 'Uit bestand',
    fromFileLine:
        'Elke waarde komt uit ferroehr.toml of de omgeving en is hier alleen-lezen. Wijzig het bestand en herstart het CDR om er een te wijzigen.',
    sections: 'Secties',
    key: 'Instelling',
    value: 'Waarde',
    unset: 'Niet ingesteld',
    empty: 'Leeg',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    settings: 'Instellingen',
};

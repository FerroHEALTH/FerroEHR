// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Integrity.en';

/** The words of `pages/Server/Integrity.tsx` in Dutch. */
export const serverIntegrity: typeof en.serverIntegrity = {
    title: 'Integriteit',
    line: 'Elke opgeslagen versie, de inhoud vergeleken met de rijen die de query-engine leest.',
    scope: 'Bereik',
    everything: 'Alles',
    oneEhr: 'Eén EPD',
    ehr: 'EPD-id',
    ehrError: 'Schrijf een EPD-id, een UUID.',
    verify: 'Nu controleren',
    result: 'Resultaat',
    notRun: 'Op deze pagina is nog geen controle uitgevoerd.',
    passed: 'Geslaagd',
    failed: 'Verschillen gevonden',
    running: 'Controleert',
    stopped: 'Gestopt',
    stoppedLine:
        'De controle stopte voor het einde. Zij zegt niets over de versies die zij niet bereikte, dus voer haar opnieuw uit. Het log van het CDR zegt misschien waarom.',
    nothing: 'Niets te controleren',
    nothingLine: 'Het CDR heeft geen versie binnen dit bereik. Controleer het EPD-id als u er een opgaf.',
    checked: 'Gecontroleerde versies',
    withBody: 'Met inhoud',
    took: 'Duur',
    mismatches: 'Verschillen',
    object: 'Geversioneerd object',
    version: 'Versie',
    kind: 'Soort',
    defect: 'Gebrek',
    truncated: (shown: number, total: number) =>
        `${String(shown)} van ${String(total)} getoond; het CDR logt elk verschil.`,
    note: 'Een mislukte controle noemt elke versie waarvan de twee kopieën verschillen; het CDR blijft lezingen bedienen.',
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverIntegrity: 'Integriteit',
};

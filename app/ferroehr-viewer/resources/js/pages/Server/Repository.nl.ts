// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Repository.en';

/** The words of `pages/Server/Repository.tsx` in Dutch. */
export const serverRepository: typeof en.serverRepository = {
    title: 'Repository',
    line: 'De identiteit van de repository en wat die bevat.',
    identity: 'Identiteit',
    systemId: 'Systeem-id',
    notSet: 'Niet ingesteld',
    versionScheme: 'Schema van versie-id',
    profile: 'Profiel',
    contents: 'Inhoud',
    contentsLine: 'EPD’s en composities tellen dossiers die niet doorzoekbaar zijn niet mee.',
    ehrs: 'EPD’s',
    compositions: 'Composities',
    versions: 'Versies van composities',
    contributions: 'Bijdragen',
    parties: 'Partijen',
    templates: 'Templates',
    storedQueries: 'Opgeslagen queries',
    archive: 'Dump en laden',
    archiveLine:
        'Schrijf elk EHR en elke partij naar een archief op het bestandssysteem van het CDR zelf, of lees er een terug.',
    dump: 'Dump…',
    dumpTitle: 'De opslag dumpen?',
    dumpLine:
        'Het CDR schrijft elk EHR en elke partij die het bewaart naar de locatie die je noemt. Het archief bevat patiëntgegevens: bewaar het zoals je de opslag bewaart. Een grote opslag duurt even.',
    dumpConfirm: 'Opslag dumpen',
    load: 'Laden…',
    loadTitle: 'Een archief in deze opslag laden?',
    loadLine:
        'Het CDR leest het archief op de locatie die je noemt en voegt toe wat erin zit. Een EHR of partij met een id dat deze opslag al heeft, slaat het over.',
    loadConfirm: 'Archief laden',
    location: 'Locatie op het CDR',
    locationLine: 'Een map op het bestandssysteem van het CDR-server, niet op jouw computer.',
    format: 'Inhoud',
    compression: 'Verpakking',
    loose: 'Losse bestanden',
    archiveLimit:
        'Het CDR stopt dit werk bij zijn eigen limiet voor een verzoek, 30 seconden tenzij de beheerder die verhoogde. Houd deze pagina open tot de uitkomst er staat.',
    archiveRole: 'Vraagt de admin-API van het CDR en de rol ADMIN.',
    dumped: 'Het CDR heeft elk EHR en elke partij gedumpt naar {at}.',
    loaded: 'Het CDR heeft het hele archief op {at} geladen.',
    leftOut: 'Overgeslagen: {count}. Al het andere is gedaan.',
    leftOutCaption: 'Wat het CDR oversloeg',
    entity: 'Onderdeel',
    reason: 'Waarom',
    noReason: 'Het CDR geeft geen reden.',
    stillRuns:
        'De viewer kreeg geen antwoord en weet dus niet of dit klaar is. Een archief verschijnt pas op de locatie als een dump compleet is, en laden kan opnieuw.',
    refusals: {
        'dump-400': 'Het CDR neemt deze locatie, inhoud of verpakking niet aan.',
        'dump-405': 'De admin-API van dit CDR staat uit.',
        'dump-409': 'Op deze locatie staat al een archief. Het CDR heeft het zo gelaten: noem een andere locatie.',
        'dump-500': 'Het CDR kon niet naar deze locatie schrijven.',
        'dump-503':
            'Het CDR stopte de dump bij zijn eigen limiet voor een verzoek. Op deze locatie staat geen archief. Verhoog `server.request_timeout` op het CDR en dump opnieuw.',
        'load-400':
            'Het archief op deze locatie is beschadigd of onvolledig, of bevat media waarvoor dit CDR geen opslag heeft.',
        'load-405': 'De admin-API van dit CDR staat uit.',
        'load-500': 'Op deze locatie staat geen archief, of het CDR mag het niet lezen.',
        'load-503':
            "Het CDR stopte het laden bij zijn eigen limiet voor een verzoek. De EHR's die klaar waren staan in de opslag. Verhoog `server.request_timeout` op het CDR en laad opnieuw voor de rest.",
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverRepository: 'Repository',
};

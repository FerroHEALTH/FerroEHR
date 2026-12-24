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
    archiveStays:
        'Houd deze pagina open tot de uitkomst er staat. Ga je weg, dan gaat het CDR door, en staat alleen in zijn log hoe het afliep.',
    starting: 'Het CDR begint…',
    atWork: 'EHR’s klaar: {ehrs}. Partijen klaar: {parties}.',
    atWorkOf: 'EHR’s klaar: {ehrs} van {total}. Partijen klaar: {parties}.',
    archiveRole: 'Vraagt de admin-API van het CDR en de rol ADMIN.',
    dumped: 'Het CDR heeft elk EHR en elke partij gedumpt naar {at}.',
    loaded: 'Het CDR heeft het hele archief op {at} geladen.',
    leftOut: 'Overgeslagen: {count}. Al het andere is gedaan.',
    leftOutCaption: 'Wat het CDR oversloeg',
    entity: 'Onderdeel',
    reason: 'Waarom',
    noReason: 'Het CDR geeft geen reden.',
    incomplete: 'Geladen, maar met een partij die het archief noch deze opslag bevat: {count}.',
    incompleteCaption: 'Wat het CDR laadde zonder een partij die erin genoemd wordt',
    unknown: {
        dump: 'De viewer kreeg geen volledig antwoord en weet dus niet hoe de dump afliep. Misschien loopt hij nog. Kijk op de locatie op het CDR: `manifest.json`, `archive.zip` of `archive.7z` staat er alleen als de dump compleet is. Je kunt dezelfde dump opnieuw vragen: het CDR weigert die zolang de eerste loopt, en als die compleet is.',
        load: 'De viewer kreeg geen volledig antwoord en weet dus niet hoe het laden afliep. Misschien loopt het nog. Herlaad deze pagina: de aantallen onder Inhoud laten zien hoe ver het kwam. Je kunt hetzelfde archief opnieuw laden: het CDR weigert dat zolang de eerste keer loopt, en slaat daarna over wat het al heeft.',
    },
    refusals: {
        'dump-400': 'Het CDR neemt deze locatie, inhoud of verpakking niet aan.',
        'dump-405': 'De admin-API van dit CDR staat uit.',
        'dump-409':
            'Op deze locatie staat al een archief, of een dump erheen loopt nog. Het CDR heeft het zo gelaten: noem een andere locatie, of wacht.',
        'dump-500': 'Het CDR kon niet naar deze locatie schrijven.',
        'load-400':
            'Het archief op deze locatie is beschadigd of onvolledig, of bevat media waarvoor dit CDR geen opslag heeft.',
        'load-405': 'De admin-API van dit CDR staat uit.',
        'load-409': 'Dit archief wordt nog geladen. Wacht tot dat klaar is en laad dan opnieuw voor wat ontbreekt.',
        'load-500': 'Op deze locatie staat geen archief, of het CDR mag het niet lezen.',
    } as Record<string, string>,
};

/** The page's name in the sidebar and the breadcrumbs. */
export const nav: typeof en.nav = {
    serverRepository: 'Repository',
};

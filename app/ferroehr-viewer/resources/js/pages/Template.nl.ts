// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import type * as en from './Template.en';

/** The words of `pages/Template.tsx` in Dutch. */
export const template: typeof en.template = {
    views: 'Weergaven van de template',
    tree: 'Boom',
    web: 'Webtemplate',
    source: 'Bron',
    compositionsTab: 'Composities',
    adl14: 'ADL 1.4 operationele template',
    adl2: 'ADL 2 operationele template',
    archetypes: '{count} archetypes',
    compositions: '{count} composities die u mag lezen',
    uploaded: 'geüpload {date}',
    downloadOpt: 'OPT downloaden',
    downloadSource: 'Bron downloaden',
    adl2NoWeb: 'Het CDR levert alleen voor een ADL 1.4-template een webtemplate. Het tabblad Bron toont deze template.',
    treeLabel: 'De knopen van de template',
    nodeLine: '{rm} · voorkomen {occurrences}',
    aqlPath: 'AQL-pad',
    flatPath: 'FLAT-pad',
    constraint: 'Beperking',
    noConstraint: 'Geen beperking op de waarde',
    to: 'tot',
    copyPath: 'Pad kopiëren',
    webLine:
        'De webtemplate is de template platgemaakt voor formulieren en het FLAT-formaat. Elk pad hieronder is een sleutel die een FLAT-compositie gebruikt.',
    webCaption: 'De FLAT-paden van de template',
    noPaths: 'Deze template bevat geen knoop die een compositie vult.',
    type: 'Type',
    occurs: 'Voorkomen',
    unitOrValues: 'Eenheid of waarden',
    code: '{count} code',
    codes: '{count} codes',
    freeText: 'vrije tekst',
    json: 'JSON',
    format: 'Bronformaat',
    opt: 'OPT (XML)',
    adl2Source: 'ADL 2 (adlt)',
    sourceFacts: '{size} KB · sha256 {digest}',
    copySource: 'Kopiëren',
    build: 'Query bouwen',
    useInBuild: 'Gebruiken in Bouwen',
    example: 'Voorbeeldcompositie downloaden',
    byCommand: 'Wie het CDR beheert, verwijdert deze template, zolang geen compositie die gebruikt, met',
};

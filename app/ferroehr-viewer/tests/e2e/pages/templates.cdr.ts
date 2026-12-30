// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { aql, fixture, get, type Answer, type Reply } from '../answer.ts';

/** The CKM vital signs operational template of the corpus, the OPT of every other ADL 1.4 template. */
const VITAL_SIGNS = new URL('../../../../../corpus/templates/ckm/vital-signs.opt', import.meta.url);

/** The prescription template, whose elements take several kinds of value; any template named for one. */
const PRESCRIPTION = new URL('../../../../../corpus/templates/ckm/eprescription-fhir.opt', import.meta.url);

/** The International Patient Summary, whose sections hold several entries each; any template named for a summary. */
const SUMMARY = new URL('../../../../../corpus/templates/ckm/international-patient-summary.opt', import.meta.url);

/** The invented template of the role whose stored code it refuses (`role-refused.json`). */
const ROLE = new URL('../../fixtures/cdr/role-template.opt', import.meta.url);

/** The operational template the ADL 1.4 template `id` stands for. */
function source(id: string): URL {
    if (id === 'Example role.v1') return ROLE;
    if (id.toLowerCase().includes('summary')) return SUMMARY;
    return id.includes('prescription') ? PRESCRIPTION : VITAL_SIGNS;
}

/** The ADL 1.4 template `id` as `accept` asks for it: its OPT, or its web template. */
function adl14(id: string, accept: string): Reply {
    return accept.startsWith('application/xml')
        ? { type: 'application/xml', body: readFileSync(source(id)) }
        : fixture('web-template.json');
}

/** An ADL 2 template as `accept` asks for it: its source, or its operational template. */
function adl2(accept: string): Reply {
    return accept.startsWith('text/plain')
        ? { ...fixture('template.adlt'), type: 'text/plain' }
        : fixture('template-opt2.json');
}

/** One template in each form the pages read, and its compositions. */
export const answers: Answer[] = [
    get(/openehr\/v1\/definition\/template\/adl1\.4\/([^/]+)/, ({ parts, accept }) => adl14(parts[0] ?? '', accept)),
    get(/openehr\/v1\/definition\/template\/adl2\/[^/]+/, ({ accept }) => adl2(accept)),
    get(/openehr\/v1\/definition\/template\/(?:adl1\.4|adl2)\/[^/]+\/example/, fixture('template-example.json')),
    aql(
        'of the compositions of a template',
        (q) => q.startsWith('SELECT e/ehr_id/value, c/uid/value') && q.includes('$template'),
        fixture('template-compositions.json'),
    ),
    aql(
        'of the count of a template',
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && / = \$template\b/.test(q),
        ({ aql: query }) =>
            fixture(
                query?.parameters.from === undefined
                    ? 'count-template-compositions.json'
                    : 'count-template-compositions-today.json',
            ),
    ),
];

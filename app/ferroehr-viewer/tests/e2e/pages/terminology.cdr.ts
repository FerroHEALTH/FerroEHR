// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { get, json, problem, type Answer } from '../answer.ts';

/** One concept of the invented code system. */
type Concept = { text: string; parent?: string; inactive?: boolean; dutch?: string };

/** An invented code system of findings, whose codes say nothing outside these journeys. */
const FINDINGS: Record<string, Concept> = {
    F1: { text: 'Finding' },
    F10: { text: 'Disorder of the respiratory system', parent: 'F1' },
    F100: { text: 'Inflammation of the lung', parent: 'F10', dutch: 'longontsteking' },
    ...Object.fromEntries(
        [
            'acquired outside a hospital',
            'acquired in a hospital',
            'caused by bacteria',
            'caused by a virus',
            'caused by a fungus',
            'of one lobe',
            'of both lungs, with a name long enough to take a second line on a phone',
            'after an operation',
            'after aspiration',
            'of a newborn',
        ].map((kind, index) => [
            `F100-${index}`,
            { text: `Inflammation of the lung ${kind}`, parent: 'F100', inactive: index === 5 },
        ]),
    ),
};

/** The terminology server's code system as the CDR's extension addresses it. */
const SYSTEM = 'http(?::|%3A)%2F%2Fexample\\.org%2Ffhir%2FCodeSystem%2Ffindings';

const neighbour = (code: string) => ({ code, text: FINDINGS[code]?.text });
const unknown = problem({ status: 404, title: 'Not Found', detail: 'the terminology does not hold this code' });

/** Whether `code` lies below `above`. */
function below(code: string, above: string): boolean {
    const parent = FINDINGS[code]?.parent;
    return parent !== undefined && (parent === above || below(parent, above));
}

/** The invented value sets of the terminology server: 13, so that a page has a next one. */
const SETS = Array.from({ length: 13 }, (_, index) => ({
    value_set_id: `http://example.org/fhir/ValueSet/example-${index + 1}`,
    title: index === 0 ? 'Problem severity' : `Example set ${index + 1}`,
    version: '2026-06',
    status: 'active',
}));

/** The terminology extension of the CDR: a code system and the value sets of its terminology server. */
export const answers: Answer[] = [
    get(new RegExp(`extensions/v1/terminology/${SYSTEM}/concept`), ({ search }) => {
        const term = (search.get('filter') ?? '').toLowerCase();
        const offset = Number(search.get('offset') ?? '0');
        const found = Object.entries(FINDINGS).filter(([, concept]) => concept.text.toLowerCase().includes(term));
        return json({
            terminology_id: 'findings',
            total: found.length,
            offset,
            concepts: found
                .slice(offset, offset + Number(search.get('fetch') ?? '25'))
                .map(([code, { text, inactive }]) => ({ code, text, inactive: inactive ?? false })),
        });
    }),
    get(new RegExp(`extensions/v1/terminology/${SYSTEM}/concept/([^/]+)`), ({ parts }) => {
        const code = parts[0] ?? '';
        const concept = FINDINGS[code];
        if (!concept) return unknown;
        return json({
            terminology_id: 'findings',
            code,
            text: concept.text,
            designations: concept.dutch ? [{ language: 'nl', text: concept.dutch }] : [],
            parents: concept.parent ? [neighbour(concept.parent)] : [],
            children: Object.keys(FINDINGS)
                .filter((child) => FINDINGS[child]?.parent === code)
                .map(neighbour),
        });
    }),
    get(new RegExp(`extensions/v1/terminology/${SYSTEM}/subsumes`), ({ search }) =>
        json({ subsumes: below(search.get('candidate') ?? '', search.get('ref_code') ?? '') }),
    ),
    get('extensions/v1/terminology/fhir/value_set', ({ search }) => {
        const title = (search.get('title') ?? '').toLowerCase();
        const start = Number(search.get('cursor') ?? '0');
        const fetch = Number(search.get('fetch') ?? '25');
        const listed = SETS.filter((set) => set.title.toLowerCase().startsWith(title));
        const next = start + fetch;
        return json({
            total: listed.length,
            value_sets: listed.slice(start, next),
            ...(next < listed.length ? { cursor: String(next) } : {}),
        });
    }),
    // A CDR whose terminology extension is off, as it is by default, serves none of these routes.
    get('extensions/v1/terminology/openehr/value_set', problem({ status: 404, title: 'Not Found' })),
    get(/extensions\/v1\/terminology\/fhir\/value_set\/([^/]+)\/count/, ({ parts }) =>
        json({ count: parts[0]?.endsWith('-3') ? null : 4 }),
    ),
    get(/extensions\/v1\/terminology\/fhir\/value_set\/[^/]+/, () =>
        json({
            terminology_id: 'http://example.org/fhir/ValueSet/example-1',
            terminology_version: '2026-06',
            terms: Object.fromEntries(
                ['Mild', 'Moderate', 'Severe', 'Life threatening'].map((text, index) => [
                    `S${index}`,
                    { code: `S${index}`, text, code_system: 'http://example.org/fhir/CodeSystem/severity' },
                ]),
            ),
        }),
    ),
];

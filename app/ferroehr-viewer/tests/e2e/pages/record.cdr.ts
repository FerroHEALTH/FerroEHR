// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, remove, type Answer } from '../answer.ts';

/** The archetype each clinical list of a record reads, with the fixture that holds its rows. */
const LISTS: [string, string][] = [
    ['EVALUATION.problem_diagnosis.', 'record-problems.json'],
    ['INSTRUCTION.medication_order.', 'record-medication.json'],
    ['EVALUATION.adverse_reaction_risk.', 'record-allergies.json'],
    ['CLUSTER.laboratory_test_analyte.', 'record-results.json'],
    ['OBSERVATION.blood_pressure.v2', 'vital-blood-pressure.json'],
    ['OBSERVATION.pulse.v2', 'vital-pulse.json'],
    ['OBSERVATION.body_temperature.v2', 'vital-temperature.json'],
    ['OBSERVATION.respiration.v2', 'vital-respiration.json'],
    ['OBSERVATION.pulse_oximetry.v1', 'vital-spo2.json'],
    ['OBSERVATION.acvpu.v1', 'vital-consciousness.json'],
    ['OBSERVATION.news2.v1', 'vital-news2.json'],
];

/**
 * The print symbols the stub's terminology answers, as FerroTERM answers UCUM `$lookup`; any other
 * unit is unknown to it, so the page keeps its code.
 */
const PRINT_SYMBOLS: Record<string, string> = { 'mm[Hg]': 'mm\u00a0Hg', Cel: '°C' };

/** A record: its EHR, its clinical lists and newest compositions, its units, and its deletion. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+/, fixture('ehr.json')),
    remove(/openehr\/v1\/admin\/ehr\/[0-9a-f-]+/, done),
    ...LISTS.map(([archetype, name]) =>
        aql(
            `of ${archetype}`,
            (q) => q.startsWith('SELECT c/uid/value, ') && q.includes(`[openEHR-EHR-${archetype}`),
            fixture(name),
        ),
    ),
    aql(
        'of the newest compositions of a record',
        (q) => q.startsWith('SELECT c/uid/value, c/name/value, c/composer/name, c/context'),
        fixture('record-recent.json'),
    ),
    get(/extensions\/v1\/terminology\/http:%2F%2Funitsofmeasure\.org\/term\/(.+)/, ({ parts, search }) => {
        const code = parts[0] ?? '';
        const symbol = PRINT_SYMBOLS[code];
        if (symbol === undefined || !search.getAll('attribute').includes('printSymbol')) {
            return json({ message: 'unknown term' }, 404);
        }
        return json({
            terminology_id: 'http://unitsofmeasure.org',
            terms: { [code]: { code, text: code, attributes: { printSymbol: symbol } } },
        });
    }),
];

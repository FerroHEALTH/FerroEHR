// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, read, remove, type Answer } from '../answer.ts';

/** The archetype each other clinical list of a record reads, with the fixture that holds its rows. */
const LISTS: [string, string][] = [
    ['INSTRUCTION.medication_order.', 'record-medication.json'],
    ['EVALUATION.adverse_reaction_risk.', 'record-allergies.json'],
    ['OBSERVATION.blood_pressure.v2', 'vital-blood-pressure.json'],
    ['OBSERVATION.pulse.v2', 'vital-pulse.json'],
    ['OBSERVATION.body_temperature.v2', 'vital-temperature.json'],
    ['OBSERVATION.respiration.v2', 'vital-respiration.json'],
    ['OBSERVATION.pulse_oximetry.v1', 'vital-spo2.json'],
    ['OBSERVATION.acvpu.v1', 'vital-consciousness.json'],
    ['OBSERVATION.news2.v1', 'vital-news2.json'],
];

/** An invented record with more problems than the viewer reads, none of them active. */
const LONG_EHR = '0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034';

/** The rows of a problem list, as the query's columns order them. */
type Problems = { columns: unknown[]; rows: (string | null)[][] };

/** The problems of `LONG_EHR`: 201 resolved ones, one more than the viewer reads. */
function manyProblems(): Problems {
    const list = read<Problems>('record-problems.json');
    const resolved = list.rows.filter((row) => row.at(-1) !== null);
    const rows = Array.from({ length: 201 }, (_, index) => {
        const uid = `4d5e6f7a-0000-4d5e-9f0a-${String(index).padStart(12, '0')}::example.cdr::1`;
        return [uid, ...(resolved[index % resolved.length] ?? []).slice(1)];
    });
    return { ...list, rows };
}

/** An invented analyte with a name longer than its column. */
const LONG_ANALYTE =
    'Extended-spectrum beta-lactamase producing Escherichia coli and Klebsiella pneumoniae by nucleic acid amplification';

/**
 * The results of a record: the fixture's, and one of each kind a page writes in its own way: below the
 * limit of detection, a text, a code's name, a small number, a stated precision and a long name.
 */
function results(): { columns: unknown[]; rows: unknown[][] } {
    const list = read<{ columns: unknown[]; rows: unknown[][] }>('record-results.json');
    const [uid] = list.rows[0] ?? [];
    const at = ['2026-12-18T09:50:00Z', 'City Lab'];
    const troponin = [uid, 'Blood tests', 'Troponin T', 5, 'ng/L', null, 0, 14, '< 14 ng/L', ...at, '<'];
    const influenza = [uid, 'Swab', 'Influenza A RNA', null, null, null, null, null, null, ...at, null, 'Not detected'];
    // Beyond the laboratory stand the bound, the text, a symbol, a proportion, a null flavour and the precision.
    const measured = (precision: number) => [null, null, null, null, null, null, null, precision];
    const bare = [null, null, null, null, null];
    const potassium = (value: number, time: string, precision: number) =>
        [
            uid,
            'Blood tests',
            'Potassium',
            value,
            'mmol/L',
            null,
            3.5,
            5.1,
            '3.5 to 5.1 mmol/L',
            time,
            'City Lab',
        ].concat(measured(precision));
    const extra = [
        potassium(4, '2026-12-17T22:00:00Z', 1),
        [uid, 'Blood tests', 'Blood group', null, ...bare, ...at, null, 'Example'],
        [uid, 'Blood tests', 'Thyrotropin', 0.0004, 'mIU/L', 'LL', 0.4, 4, '0.4 to 4 mIU/L', ...at],
        [uid, 'Swab', LONG_ANALYTE, null, ...bare, ...at, null, 'Not detected'],
    ];
    // The query answers the newest first; the column at index 9 holds the time.
    const time = (row: unknown[]) => Date.parse(String(row[9]));
    const rows = [...list.rows, troponin, influenza, ...extra].sort((a, b) => time(b) - time(a));
    return { ...list, rows };
}

/**
 * The print symbols the stub's terminology answers, as FerroTERM answers UCUM `$lookup`; any other
 * unit is unknown to it, so the page keeps its code.
 */
const PRINT_SYMBOLS: Record<string, string> = { 'mm[Hg]': 'mm\u00a0Hg', Cel: '°C' };

/** A record: its EHR, its clinical lists and newest compositions, its units, and its deletion. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/[0-9a-f-]+/, fixture('ehr.json')),
    remove(/openehr\/v1\/admin\/ehr\/[0-9a-f-]+/, done),
    aql(
        'of the problems',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-EVALUATION.problem_diagnosis.'),
        ({ aql }) => (aql?.parameters.ehr_id === LONG_EHR ? json(manyProblems()) : fixture('record-problems.json')),
    ),
    aql(
        'of the laboratory results',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-CLUSTER.laboratory_test_analyte.'),
        () => json(results()),
    ),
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, read, remove, type Answer, type Asked, type Reply } from '../answer.ts';
import { ARCHIVED_SINCE, ARCHIVED_UNLISTED_EHR, isArchived } from '../archived.ts';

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

/** The results of a record: the fixture's, with one below its limit of detection and one that is a text. */
function results(): { columns: unknown[]; rows: unknown[][] } {
    const list = read<{ columns: unknown[]; rows: unknown[][] }>('record-results.json');
    const [uid] = list.rows[0] ?? [];
    const at = ['2026-12-18T09:50:00Z', 'City Lab'];
    const troponin = [uid, 'Blood tests', 'Troponin T', 5, 'ng/L', null, 0, 14, '< 14 ng/L', ...at, '<'];
    const influenza = [uid, 'Swab', 'Influenza A RNA', null, null, null, null, null, null, ...at, null, 'Not detected'];
    return { ...list, rows: [...list.rows, troponin, influenza] };
}

/**
 * The print symbols the stub's terminology answers, as FerroTERM answers UCUM `$lookup`; any other
 * unit is unknown to it, so the page keeps its code.
 */
const PRINT_SYMBOLS: Record<string, string> = { 'mm[Hg]': 'mm\u00a0Hg', Cel: '°C' };

/** `reply` for a record, and no row for an archived one. */
function listed(reply: (asked: Asked) => Reply): (asked: Asked) => Reply {
    return (asked) => (isArchived(asked.aql?.parameters.ehr_id) ? json({ columns: [], rows: [] }) : reply(asked));
}

/** A record: its EHR, its clinical lists and newest compositions, its units, and its deletion. */
export const answers: Answer[] = [
    get(/openehr\/v1\/ehr\/([0-9a-f-]+)/, ({ parts }) =>
        parts[0] === ARCHIVED_UNLISTED_EHR
            ? { ...fixture('ehr.json'), headers: { 'ferroehr-archived-since': ARCHIVED_SINCE } }
            : fixture('ehr.json'),
    ),
    remove(/openehr\/v1\/admin\/ehr\/[0-9a-f-]+/, done),
    aql(
        'of the problems',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-EVALUATION.problem_diagnosis.'),
        listed(({ aql }) =>
            aql?.parameters.ehr_id === LONG_EHR ? json(manyProblems()) : fixture('record-problems.json'),
        ),
    ),
    aql(
        'of the laboratory results',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-CLUSTER.laboratory_test_analyte.'),
        listed(() => json(results())),
    ),
    ...LISTS.map(([archetype, name]) =>
        aql(
            `of ${archetype}`,
            (q) => q.startsWith('SELECT c/uid/value, ') && q.includes(`[openEHR-EHR-${archetype}`),
            listed(() => fixture(name)),
        ),
    ),
    aql(
        'of the newest compositions of a record',
        (q) => q.startsWith('SELECT c/uid/value, c/name/value, c/composer/name, c/context'),
        listed(() => fixture('record-recent.json')),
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

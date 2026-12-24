// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, read, remove, type Answer, type Asked, type Reply } from '../answer.ts';
import { ARCHIVED_SINCE, ARCHIVED_UNLISTED_EHR, isArchived } from '../archived.ts';

/** The archetype each other clinical list of a record reads, with the fixture that holds its rows. */
const LISTS: [string, string][] = [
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
type Problems = { columns: unknown[]; rows: unknown[][] };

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
    const self = { _type: 'PARTY_SELF' };
    const troponin = [uid, self, 'Blood tests', 'Troponin T', 5, 'ng/L', null, 0, 14, '< 14 ng/L', ...at, '<'];
    const influenza = [
        uid,
        self,
        'Swab',
        'Influenza A RNA',
        null,
        null,
        null,
        null,
        null,
        null,
        ...at,
        null,
        'Not detected',
    ];
    const ferritin = (value: number, time: string) => [
        uid,
        self,
        'Blood tests',
        'Ferritin',
        value,
        'ug/L',
        null,
        30,
        300,
        '30 to 300 ug/L',
        time,
        'City Lab',
    ];
    // Newest first as the CDR answers them, a partial time by its lowest moment and an unreadable one last.
    const times = [
        ferritin(48, '2026-12-18T10'),
        ferritin(46, '2026-12-17T10:42:00,5+01'),
        ferritin(45, '2026-12-16T10:42:00+02:00'),
        ferritin(44, '2026-12-10T08:15:00Z'),
        ferritin(43, '2026-12-09T08:15:00+00:00'),
        ferritin(39, '2026-05'),
        ferritin(35, 'before the summer'),
    ];
    return { ...list, rows: [...list.rows, troponin, influenza, ...times] };
}

/** Rows of a record's list, and the answers that hold them. */
type Rows = { columns: unknown[]; rows: unknown[][] };

/** A relative of the patient, whom an entry of the record can be about (RM 1.2.0 `ENTRY.subject`). */
const FOETUS = {
    _type: 'PARTY_RELATED',
    name: 'Foetus 1',
    relationship: {
        _type: 'DV_CODED_TEXT',
        value: 'foetus',
        defining_code: {
            _type: 'CODE_PHRASE',
            terminology_id: { _type: 'TERMINOLOGY_ID', value: 'openehr' },
            code_string: '3',
        },
    },
};

/** The composition of the order the stub's step cancelled. */
const CANCELLED = '3a4b5c6d-2e3f-4a4b-8c8d-0e1f2a3b4c5d::example.cdr::1';

/** The composition of the order the stub's steps suspended and set going again. */
const RESUMED = '4b5c6d7e-3f4a-4b5c-8d9e-1f2a3b4c5d6e::example.cdr::1';

/** The medication orders: the fixture's, and one a step cancelled and one that was suspended and goes on. */
function orders(): Rows {
    const list = read<Rows>('record-medication.json');
    const at = '2026-12-16T09:00:00Z';
    const self = { _type: 'PARTY_SELF' };
    const naproxen = [CANCELLED, self, 'Naproxen 250 mg', '250 mg, twice a day', 'Oral', at, null, 'Dr Kim Example'];
    const ibuprofen = [RESUMED, self, 'Ibuprofen 400 mg', '400 mg as needed', 'Oral', at, null, 'Dr Kim Example'];
    return { ...list, rows: [...list.rows, naproxen, ibuprofen] };
}

/** The steps on the record's orders: the cancelled one, and one that names no order. */
function steps(): Rows {
    const list = read<Rows>('record-steps.json');
    const path = '/content[openEHR-EHR-INSTRUCTION.medication_order.v3]';
    return {
        ...list,
        rows: [
            [RESUMED, path, '2026-12-18T09:00:00Z', '245', 'active', 'Medication recommenced'],
            [RESUMED, path, '2026-12-17T12:00:00Z', '530', 'suspended', 'Administrations suspended'],
            [CANCELLED, path, '2026-12-17T10:00:00Z', '528', 'cancelled', 'Medication course cancelled'],
            [null, null, '2026-12-16T10:00:00Z', '532', 'completed', 'Medication course completed'],
        ],
    };
}

/** The allergies: the fixture's, and one of a foetus. */
function allergies(): Rows {
    const list = read<Rows>('record-allergies.json');
    const [uid] = list.rows[0] ?? [];
    return { ...list, rows: [...list.rows, [uid, FOETUS, 'Rhesus D antigen', 'Haemolysis']] };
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
    aql(
        'of the medication orders',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-INSTRUCTION.medication_order.'),
        listed(() => json(orders())),
    ),
    aql(
        'of the steps that ended or halted an order',
        (q) => q.startsWith('SELECT a/instruction_details/'),
        listed(() => json(steps())),
    ),
    aql(
        'of the allergies',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-EVALUATION.adverse_reaction_risk.'),
        listed(() => json(allergies())),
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

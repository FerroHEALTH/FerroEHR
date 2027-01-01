// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, read, remove, type Answer, type Asked, type Reply } from '../answer.ts';
import { TWIN_EHRS } from '../apart.ts';
import { isArchived } from '../archived.ts';
import { DRAFTS_EHR, draftedRows } from '../drafts.ts';

/** The archetype each other clinical list of a record reads, with the fixture that holds its rows. */
const LISTS: [string, string][] = [
    ['OBSERVATION.blood_pressure.', 'vital-blood-pressure.json'],
    ['OBSERVATION.pulse.', 'vital-pulse.json'],
    ['OBSERVATION.body_temperature.', 'vital-temperature.json'],
    ['OBSERVATION.respiration.', 'vital-respiration.json'],
    ['OBSERVATION.pulse_oximetry.', 'vital-spo2.json'],
    ['OBSERVATION.acvpu.', 'vital-consciousness.json'],
    ['OBSERVATION.news2.', 'vital-news2.json'],
];

/** An invented record with more problems than the viewer reads, none of them active. */
const LONG_EHR = '0be44f2a-6c1d-4f8e-a3b2-7e5d4c9f9034';

/** The rows of a problem list, as the query's columns order them. */
type Problems = { columns: unknown[]; rows: unknown[][] };

/** The problems of `LONG_EHR`: 201 resolved ones, one more than the viewer reads. */
function manyProblems(): Problems {
    const list = read<Problems>('record-problems.json');
    const resolved = list.rows.filter((row) => row[9] !== null);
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
    const self = { _type: 'PARTY_SELF' };
    const troponin = [uid, '532', self, 'Blood tests', 'Troponin T', 5, 'ng/L', null, 0, 14, '< 14 ng/L', ...at, '<'];
    const influenza = [
        uid,
        '532',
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
        '532',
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
    // Beyond the laboratory stand the bound, the text, a symbol, a proportion, a null flavour and the precision.
    const measured = (precision: number) => [null, null, null, null, null, null, null, precision];
    const bare = [null, null, null, null, null];
    const potassium = (value: number, time: string, precision: number) => [
        uid,
        '532',
        self,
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
        ...measured(precision),
    ];
    const extra = [
        potassium(4, '2026-12-17T22:00:00Z', 1),
        [uid, '532', self, 'Blood tests', 'Blood group', null, ...bare, ...at, null, 'Example'],
        [uid, '532', self, 'Blood tests', 'Thyrotropin', 0.0004, 'mIU/L', 'LL', 0.4, 4, '0.4 to 4 mIU/L', ...at],
        [uid, '532', self, 'Swab', LONG_ANALYTE, null, ...bare, ...at, null, 'Not detected'],
    ];
    // The oldest C-reactive protein, three weeks before the others, was below what the test measures.
    const listed = list.rows.map((row) =>
        row[4] === 'C-reactive protein' && String(row[11]).startsWith('2026-11-27')
            ? [...row.slice(0, 5), 5, ...row.slice(6), '<']
            : row,
    );
    // The query answers the newest first; the column at index 11 holds the time.
    const time = (row: unknown[]) => Date.parse(String(row[11]));
    const dated = [...listed, troponin, influenza, ...extra].sort((a, b) => time(b) - time(a));
    return { ...list, rows: [...dated, ...times] };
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
    const naproxen = [
        CANCELLED,
        '532',
        self,
        'Naproxen 250 mg',
        '250 mg, twice a day',
        'Oral',
        at,
        null,
        'Dr Kim Example',
    ];
    const ibuprofen = [
        RESUMED,
        '532',
        self,
        'Ibuprofen 400 mg',
        '400 mg as needed',
        'Oral',
        at,
        null,
        'Dr Kim Example',
    ];
    return { ...list, rows: [...list.rows, naproxen, ibuprofen] };
}

/** The steps on the record's orders: the cancelled one, and one that names no order. */
function steps(): Rows {
    const list = read<Rows>('record-steps.json');
    const path = '/content[openEHR-EHR-INSTRUCTION.medication_order.v3]';
    return {
        ...list,
        rows: [
            [RESUMED, '532', path, '2026-12-18T09:00:00Z', '245', 'active', 'Medication recommenced'],
            [RESUMED, '532', path, '2026-12-17T12:00:00Z', '530', 'suspended', 'Administrations suspended'],
            [CANCELLED, '532', path, '2026-12-17T10:00:00Z', '528', 'cancelled', 'Medication course cancelled'],
            [null, '532', null, '2026-12-16T10:00:00Z', '532', 'completed', 'Medication course completed'],
        ],
    };
}

/** Invented records by what they hold of allergies: statements alone, statements beside allergies, and nothing. */
const STATED_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b01';
const BESIDE_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b02';
const SILENT_EHR = '5a0c7d1e-3b42-4f6a-9d85-1c2e3f4a5b03';

/** A statement of a record: its archetype, what it excludes, its words, its comment, its reason and its two times. */
function statement(place: number, archetype: string, cells: (string | null)[], start: string | null): unknown[] {
    const uid = `6b1d8e2f-0000-4a5b-8c6d-${String(place).padStart(12, '0')}::example.cdr::1`;
    return [
        uid,
        '532',
        { _type: 'PARTY_SELF' },
        `openEHR-EHR-EVALUATION.${archetype}`,
        ...cells,
        start,
        '2025-06-03T08:10:00Z',
    ];
}

/** The statements of the records that hold some: short and long ones, older than the allergies beside them. */
function statements(ehrId: string | undefined): unknown[][] {
    const exclusion = statement(
        1,
        'exclusion_global.v1',
        [
            'at0007',
            'No known allergy to medication, to food or to latex; not asked about insect venom, pollen or other substances in the environment',
            'Told by the daughter of the patient at the intake for the day surgery',
            null,
        ],
        '2024-02-01T09:00:00+01:00',
    );
    const other = statement(1, 'exclusion_global.v1', ['at0005', 'No known medications', null, null], null);
    if (ehrId === BESIDE_EHR) return [exclusion, other];
    if (ehrId !== STATED_EHR) return [];
    const unconscious =
        'The patient was brought in unconscious after an accident and no relative or general practitioner could be reached';
    const absences = [
        'allergies',
        'current medication',
        'past procedures',
        'immunisations',
        'implants',
        'pregnancy',
    ].map((kind, index) =>
        statement(
            2 + index,
            'absence.v2',
            [null, `No information about ${kind}`, null, index === 0 ? unconscious : null],
            index % 2 === 0 ? '2023-07-14T22:40:00+02:00' : null,
        ),
    );
    return [exclusion, other, ...absences];
}

/** The allergies: the fixture's, and one of a foetus. */
function allergies(): Rows {
    const list = read<Rows>('record-allergies.json');
    const [uid] = list.rows[0] ?? [];
    return { ...list, rows: [...list.rows, [uid, '532', FOETUS, 'Rhesus D antigen', 'Haemolysis']] };
}

/** `reply` for a record, and no row for an archived one. */
function listed(reply: (asked: Asked) => Reply): (asked: Asked) => Reply {
    return (asked) => {
        const ehrId = asked.aql?.parameters.ehr_id;
        // The older of a patient's two records holds nothing, and the newer one does.
        if (isArchived(ehrId) || ehrId === TWIN_EHRS[1]) return json({ columns: [], rows: [] });
        const drafted = ehrId === DRAFTS_EHR ? draftedRows(asked.aql?.q ?? '') : null;
        return drafted === null ? reply(asked) : json({ columns: [], rows: drafted });
    };
}

/** How a query of a list opens: the version that holds each row and its lifecycle state. */
const WITH_STATE = 'SELECT c/uid/value, v/lifecycle_state/defining_code/code_string, ';

/** Whether `q` asks for the entries of a list, and not for the sections around them. */
const ofRecord = (q: string) => q.startsWith('SELECT c/uid/value, ') && !q.includes(' CONTAINS SECTION s ');

/** A record: its EHR, its clinical lists and newest compositions, and its deletion. */
export const answers: Answer[] = [
    // Every record is here but the one `import-extract.cdr.ts` imports.
    get(/openehr\/v1\/ehr\/(?!3e8b1f60-)[0-9a-f-]+/, fixture('ehr.json')),
    remove(/openehr\/v1\/admin\/ehr\/[0-9a-f-]+/, done),
    aql(
        'of the problems',
        (q) => ofRecord(q) && q.includes('[openEHR-EHR-EVALUATION.problem_diagnosis.'),
        listed(({ aql }) =>
            aql?.parameters.ehr_id === LONG_EHR ? json(manyProblems()) : fixture('record-problems.json'),
        ),
    ),
    aql(
        'of the sections around the entries of a list',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes(' CONTAINS SECTION s '),
        listed(({ aql }) =>
            fixture(
                aql?.q.includes('.problem_diagnosis.') ? 'record-problem-sections.json' : 'record-no-sections.json',
            ),
        ),
    ),
    aql(
        'of the laboratory results',
        (q) => q.startsWith('SELECT c/uid/value, ') && q.includes('[openEHR-EHR-CLUSTER.laboratory_test_analyte.'),
        listed(() => json(results())),
    ),
    aql(
        'of the medication orders',
        (q) => ofRecord(q) && q.includes('[openEHR-EHR-INSTRUCTION.medication_order.'),
        listed(() => json(orders())),
    ),
    aql(
        'of the steps that ended or halted an order',
        (q) => q.startsWith('SELECT a/instruction_details/'),
        listed(() => json(steps())),
    ),
    aql(
        'of the allergies',
        (q) => ofRecord(q) && q.includes('[openEHR-EHR-EVALUATION.adverse_reaction_risk.'),
        listed(({ aql }) =>
            [STATED_EHR, SILENT_EHR].includes(aql?.parameters.ehr_id ?? '')
                ? json({ columns: [], rows: [] })
                : json(allergies()),
        ),
    ),
    aql(
        'of the statements that something is not there or not known',
        (q) => ofRecord(q) && q.includes('[openEHR-EHR-EVALUATION.exclusion_global.'),
        listed(({ aql }) => json({ columns: [], rows: statements(aql?.parameters.ehr_id) })),
    ),
    ...LISTS.map(([archetype, name]) =>
        aql(
            `of ${archetype}`,
            (q) => q.startsWith('SELECT c/uid/value, ') && q.includes(`[openEHR-EHR-${archetype}`),
            listed(() => fixture(name)),
        ),
    ),
    aql(
        'of the drafts of a record',
        (q) => q.startsWith(`${WITH_STATE}c/name/value FROM`),
        listed(() => json({ columns: [], rows: [] })),
    ),
    aql(
        'of the finished versions beneath the drafts of a record',
        (q) => q.startsWith('SELECT v/uid/value FROM EHR e CONTAINS VERSIONED_OBJECT vo ') && q.includes('$object0'),
        listed(() => json({ columns: [], rows: [] })),
    ),
    aql(
        'of the newest compositions of a record',
        (q) => q.startsWith(`${WITH_STATE}c/name/value, c/composer, c/context`),
        listed(() => fixture('record-recent.json')),
    ),
];

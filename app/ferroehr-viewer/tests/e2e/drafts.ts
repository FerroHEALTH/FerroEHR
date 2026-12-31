// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

// An invented record in which work is not finished: drafts over a finished version, entries of a
// draft, and problems that came back or are in remission after a dated end.

/** The record, of the fixture's fourth patient. */
export const DRAFTS_EHR = 'c82b5e16-4d7a-4f90-b3e1-6a0d9c2f5520';

/** The version `version` of the composition numbered `number`. */
const uid = (number: number, version: number) =>
    `d4a7c1e0-5b2f-4c39-8e6a-0000000000${String(number).padStart(2, '0')}::hospital-north.example.org::${version}`;

/** The entry's subject, the patient. */
const SELF = { _type: 'PARTY_SELF' };

/** A professional by the name alone. */
const named = (name: string) => ({ _type: 'PARTY_IDENTIFIED', name });

const [FINISHED, DRAFT, GIVEN_UP] = ['532', '553', '801'];

const DISCHARGE = 'Multidisciplinary discharge summary with medication reconciliation and follow-up planning';
const ONCOLOGY = 'Haematology and oncology outpatient consultation';

/** A problem: its composition, name, code, onset, composer, end, and its resolution phase and remission. */
const problem = (
    [holder, state]: [string, string],
    [name, code]: [string, string],
    [onset, composer, end]: [string, string, string | null],
    { active = null, phase = null, remission = null }: Partial<Record<'active' | 'phase' | 'remission', string | null>>,
) => [
    holder,
    state,
    SELF,
    name,
    'ICD-10',
    code,
    onset,
    null,
    named(composer),
    end,
    null,
    null,
    null,
    null,
    null,
    null,
    active,
    phase,
    null,
    remission,
];

const PROBLEMS = [
    problem(
        [uid(1, 4), DRAFT],
        [
            'Invasive ductal carcinoma of the left breast, oestrogen receptor positive, with axillary lymph nodes',
            'C50.4',
        ],
        ['2018-03', 'Dr Maximiliane van den Bergh-Oosterhuis', '2021-08-16'],
        { active: 'at0026', phase: 'at0097' },
    ),
    problem(
        [uid(2, 1), FINISHED],
        ['Diffuse large B-cell lymphoma', 'C83.3'],
        ['2019-11', 'Dr Pat Example', '2022-05'],
        { remission: 'at0090' },
    ),
    problem([uid(3, 1), FINISHED], ['Asthma', 'J45.9'], ['1994', 'GP Lou Sample', '2003'], { active: 'at0026' }),
    problem(
        [uid(4, 1), FINISHED],
        ['Fracture of the lower end of the left radius', 'S52.5'],
        ['2021-06', 'Emergency department', '2021-08'],
        {},
    ),
];

const at = '2026-12-16T09:00:00Z';
const ORDERS = [
    [uid(1, 4), DRAFT, SELF, 'Tamoxifen 20 mg film-coated oral tablet', '20 mg, once a day', 'Oral', at, null],
    [
        uid(5, 1),
        FINISHED,
        SELF,
        'Enoxaparin sodium 40 mg/0.4 mL injection',
        '40 mg once a day',
        'Subcutaneous',
        at,
        null,
    ],
];

const ALLERGIES = [
    [uid(6, 2), DRAFT, SELF, 'Amoxicillin with clavulanic acid', 'Generalised urticaria', 'at0064', 'Likely'],
    [uid(7, 1), FINISHED, SELF, 'Latex', 'Contact dermatitis', 'at0065', 'Confirmed'],
];

const result = (state: string, value: number, time: string) => [
    uid(8, 1),
    state,
    SELF,
    'Full blood count',
    'Neutrophil granulocytes, absolute count',
    value,
    '10*9/L',
    null,
    1.8,
    7.7,
    '1.8 to 7.7 10*9/L',
    time,
    'City Lab',
];

/** The rows by the part of the query that asks for them. */
const LISTS: [string, unknown[][]][] = [
    ['problem_diagnosis.', PROBLEMS],
    ['medication_order.', ORDERS],
    ['adverse_reaction_risk.', ALLERGIES],
    [
        'laboratory_test_analyte.',
        [result(DRAFT, 1.2, '2026-12-18T09:50:00Z'), result(FINISHED, 3.4, '2026-12-11T09:40:00Z')],
    ],
    ['OBSERVATION.pulse.', [[uid(9, 1), DRAFT, SELF, '2026-12-18T10:42:00Z', 104, 'H', '/min']]],
    ['OBSERVATION.', []],
    // The step of a draft leaves the state of its order open.
    [
        'CONTAINS ACTION a',
        [[uid(5, 1), DRAFT, null, '2026-12-18T08:00:00Z', '532', 'completed', 'Medication course completed']],
    ],
    // The finished versions, before the drafts, whose query names no versioned object.
    ['VERSIONED_OBJECT vo', [[uid(1, 3)], [uid(1, 2)], [uid(6, 1)]]],
    [
        "code_string = '553'",
        [
            [uid(1, 4), DRAFT, DISCHARGE],
            [uid(6, 2), GIVEN_UP, 'Allergy assessment'],
        ],
    ],
    [
        'c/composer, c/context',
        [
            [uid(1, 4), DRAFT, DISCHARGE, named('Dr Maximiliane van den Bergh-Oosterhuis'), '2026-12-18T11:20:00Z'],
            [uid(9, 1), DRAFT, 'Vital signs', named('Sam Example'), '2026-12-18T10:42:00Z'],
            [uid(2, 1), FINISHED, ONCOLOGY, named('Dr Pat Example'), '2026-12-12T13:15:00Z'],
            [uid(6, 2), GIVEN_UP, 'Allergy assessment', named('Lee Sample'), '2026-12-11T08:15:00Z'],
        ],
    ],
];

/** The rows of the record a query of a list answers, `null` for a query this record adds nothing to. */
export function draftedRows(q: string): unknown[][] | null {
    if (q.includes(' CONTAINS SECTION s ')) return [];
    return LISTS.find(([part]) => q.includes(part))?.[1] ?? null;
}

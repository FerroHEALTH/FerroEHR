// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vite-plus/test';

import type { BuildPoint, BuildRoot, Built } from '@/types/view';

import {
    compose,
    handedOver,
    handOver,
    lacks,
    operatorsOf,
    taken,
    unfinished,
    type Condition,
    type Spec,
} from './build';

/** The AQL of each case by its name; `tests/it/build.rs` holds every one against the CDR's own parser. */
const written = JSON.parse(readFileSync('tests/fixtures/built-queries.json', 'utf8')) as Record<string, string>;

const entry = (predicate: string, within: string[] = []): BuildRoot => ({
    key: `/${within.join('/')}/${predicate}`,
    rmType: 'OBSERVATION',
    predicate,
    within,
    path: [...within, `OBSERVATION[${predicate}]`]
        .map((step, index) => step.replace(/^[A-Z]+/, index === 0 ? 'content' : 'items'))
        .join('/'),
});
const EVENT = 'data[at0001]/events[at0006]';

const point = (id: string, root: BuildRoot, more: Partial<BuildPoint> = {}): BuildPoint => ({
    key: id,
    id,
    label: id,
    place: '',
    rmType: 'DV_QUANTITY',
    root,
    path: `${EVENT}/data[at0003]/items[at0004]/value`,
    event: EVENT,
    compared: 'magnitude',
    units: ['mm[Hg]'],
    choices: [],
    ...more,
});

const pulse = 'openEHR-EHR-OBSERVATION.pulse.v2';
const built: Built = {
    id: 'Example vital signs.v1',
    composition: 'openEHR-EHR-COMPOSITION.encounter.v1',
    points: [
        point('systolic', entry('openEHR-EHR-OBSERVATION.blood_pressure.v2')),
        point('weight', entry('openEHR-EHR-OBSERVATION.body_weight.v2'), { units: ['kg', '[lb_av]'] }),
        { ...point('rest', entry(`${pulse}, 'Pulse at rest'`), { units: ['/min'] }), id: 'rate' },
        { ...point('exercise', entry(`${pulse}, 'Pulse after exercise'`), { units: ['/min'] }), id: 'rate' },
        point('regular', entry('openEHR-EHR-OBSERVATION.blood_pressure.v2'), {
            rmType: 'DV_BOOLEAN',
            path: `${EVENT}/data[at0003]/items[at1005]/value`,
            compared: 'value',
            units: [],
        }),
        point('admission', entry(pulse, ["SECTION[openEHR-EHR-SECTION.adhoc.v1, 'Admission']"]), { units: [] }),
        point(
            'status',
            { key: '', rmType: '', predicate: '', within: [], path: '' },
            {
                rmType: 'DV_TEXT',
                path: 'context/other_context[at0001]/items[at0005]/value',
                event: null,
                compared: 'value',
                units: [],
            },
        ),
    ],
    leftOut: {},
};

const spec: Spec = {
    shape: 'points',
    points: ['systolic'],
    conditions: [],
    all: true,
    groups: [],
    everyone: false,
    order: 'newest',
    limit: '100',
};

const above = (key: string, value: string, unit = ''): Condition => ({ key, op: '>', value, unit });
const systolic: Condition = { key: 'systolic', op: '>=', value: '140', unit: '' };

/** The data points `views::build` reads from the test template `two-observations.opt`. */
const twice = JSON.parse(readFileSync('tests/fixtures/two-observations.json', 'utf8')) as Built;
const [rest = '', exercise = '', category = ''] = twice.points.map(({ key }) => key);
const low: Condition = { key: rest, op: '=', value: 'low', unit: '' };
const high: Condition = { key: exercise, op: '=', value: 'high', unit: '' };

/** Each query the deployment probe runs on a real CDR, over that template. */
const probed: Record<string, Spec> = {
    'probe: one of two entries': { ...spec, points: [rest] },
    'probe: both entries': { ...spec, points: [rest, exercise] },
    'probe: either entry counted': { ...spec, shape: 'count', all: false, conditions: [low, high] },
    'probe: one entry counted': { ...spec, shape: 'count', conditions: [low] },
    'probe: the kind of the document': {
        ...spec,
        points: [category],
        conditions: [{ key: category, op: '=', value: '433', unit: '' }],
    },
    'probe: everyone counted': { ...spec, shape: 'count', conditions: [low], everyone: true },
};

/** Each case of a query: the form that writes it. */
const cases: Record<string, Spec> = {
    'a value with its meaning, newest first': { ...spec, conditions: [systolic] },
    'a count that needs both entries': {
        ...spec,
        shape: 'count',
        conditions: [above('systolic', '140'), above('weight', '90', 'kg')],
    },
    'a count that needs one of two entries': {
        ...spec,
        shape: 'count',
        all: false,
        conditions: [above('systolic', '140'), above('weight', '90', 'kg')],
    },
    'the EHRs of a template': { ...spec, shape: 'ehrs', limit: '' },
    'two entries of one archetype': { ...spec, points: ['rest', 'exercise'] },
    'one entry of two': { ...spec, points: ['rest'] },
    'an entry in its section': { ...spec, points: ['admission'], conditions: [above('admission', '100', '/min')] },
    'a group beside a condition': {
        ...spec,
        shape: 'count',
        conditions: [systolic],
        groups: [{ all: false, conditions: [{ ...systolic, op: '<', value: '90' }, above('weight', '120', 'kg')] }],
    },
    'an entry or the document itself': {
        ...spec,
        shape: 'compositions',
        all: false,
        conditions: [above('systolic', '140'), { key: 'status', op: '=', value: 'final', unit: '' }],
    },
    'a yes or no': {
        ...spec,
        shape: 'count',
        conditions: [systolic, { key: 'regular', op: '=', value: 'false', unit: '' }],
    },
    'entries about everyone': { ...spec, everyone: true },
    'one entry the match needs and one it does not': {
        ...spec,
        points: ['systolic', 'weight'],
        conditions: [systolic],
    },
};

describe('compose', () => {
    it('finds each bound for which a condition may hold, with its number beside it', () => {
        const clause = (op: Condition['op'], key = 'systolic', value = '300') =>
            compose(built, { ...spec, shape: 'count', conditions: [{ key, op, value, unit: 'kg' }] })
                .aql.split('\n  AND ')
                .at(-1);
        const at = 'o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value';
        const above = `${at}/magnitude_status matches {'>', '>='}`;
        const below = `${at}/magnitude_status matches {'<', '<='}`;
        expect(clause('<=')).toBe(`(${at}/magnitude <= $v1 OR ${below})`);
        expect(clause('=')).toBe(
            `(${at}/magnitude = $v1 OR (${above} AND ${at}/magnitude < $v1) OR (${below} AND ${at}/magnitude > $v1))`,
        );
        expect(clause('!=')).toBe(`(${at}/magnitude != $v1 OR ${at}/magnitude_status matches {'<', '<=', '>', '>='})`);
        expect(clause('=', 'status', 'final')).not.toContain('magnitude_status');
    });

    it.each(Object.entries(cases))('%s', (name, asked) => {
        expect(compose(built, asked).aql).toBe(written[name]);
    });

    it.each(Object.entries(probed))('%s', (name, asked) => {
        expect(compose(twice, asked).aql).toBe(written[name]);
    });

    it('has a case for every query the parser is asked about', () => {
        expect(Object.keys(written)).toEqual([...Object.keys(cases), ...Object.keys(probed)]);
    });

    it('sends every compared value and unit as a parameter, numbered on through a group', () => {
        const composed = compose(built, cases['a group beside a condition'] ?? spec);
        expect(composed.parameters).toEqual({
            template: 'Example vital signs.v1',
            v1: '140',
            v2: '90',
            v3: '120',
            v3_unit: 'kg',
        });
    });

    it('compares a point whose codes are known by its code, sent as text', () => {
        const composed = compose(twice, probed['probe: the kind of the document'] ?? spec);
        expect(composed.aql).toContain('c/category/value AS category');
        expect(composed.aql).toContain('AND c/category/defining_code/code_string = $v1');
        expect(composed.parameters).toEqual({ template: 'ferroehr_two_observations.v1', v1: '"433"' });
    });

    it('writes a yes or no as the boolean it is, never as a text in a parameter', () => {
        const asked = cases['a yes or no'] ?? spec;
        expect(compose(built, asked).aql).toContain('items[at1005]/value/value = false');
        expect(compose(built, asked).parameters).toEqual({ template: built.id, v1: '140' });
        const regular = built.points.find(({ key }) => key === 'regular');
        expect(operatorsOf(regular)).toEqual(['=', '!=']);
        const condition = { key: 'regular', op: '=' as const, unit: '' };
        expect(lacks({ ...condition, value: 'maybe' }, regular)).toBe('value');
        expect(lacks({ ...condition, value: 'true' }, regular)).toBeNull();
    });

    it('sends a text that reads as a number as a text', () => {
        const status = { key: 'status', op: '=' as const, value: '12', unit: '' };
        expect(compose(built, { ...spec, shape: 'count', conditions: [status] }).parameters['v1']).toBe('"12"');
        expect(compose(built, { ...spec, shape: 'count', conditions: [systolic] }).parameters['v1']).toBe('140');
    });

    it('asks for one of two entries of an archetype by its name, and gives each a column of its own', () => {
        const one = compose(built, { ...spec, points: ['rest'] }).aql;
        expect(one).toContain(`OBSERVATION o[${pulse}, 'Pulse at rest']`);
        expect(one).not.toContain('Pulse after exercise');
        const both = compose(built, { ...spec, points: ['rest', 'exercise'] }).aql;
        expect(both).toMatch(/'Pulse at rest' and .*\/magnitude AS rate,/);
        expect(both).toMatch(/'Pulse after exercise' and .*\/magnitude AS rate_2,/);
    });

    it('requires no entry that a match can do without', () => {
        const any = compose(built, cases['a count that needs one of two entries'] ?? spec).aql;
        expect(any).not.toContain('CONTAINS OBSERVATION');
        expect(any).toContain(' OR ');
    });

    it('counts a document once', () => {
        expect(compose(built, { ...spec, shape: 'count' }).aql).toContain('COUNT(DISTINCT c/uid/value)');
    });

    it('brackets no group of one condition', () => {
        const group = { all: false, conditions: [{ ...systolic, value: '90' }] };
        expect(compose(built, { ...spec, groups: [group] }).aql).toBe(
            compose(built, { ...spec, conditions: [{ ...systolic, value: '90' }] }).aql,
        );
    });
});

describe('a condition that is not complete', () => {
    const at = (key: string) => built.points.find((candidate) => candidate.key === key);

    it('holds the query back until it has a value, a number and a unit', () => {
        expect(lacks({ ...systolic, value: ' ' }, at('systolic'))).toBe('value');
        expect(lacks({ ...systolic, value: '7,5' }, at('systolic'))).toBe('number');
        expect(lacks(systolic, at('systolic'))).toBeNull();
        expect(lacks(above('weight', '90'), at('weight'))).toBe('unit');
        expect(lacks(above('admission', '90'), at('admission'))).toBe('unit');
        expect(lacks(above('weight', '90', 'kg'), at('weight'))).toBeNull();
        const open = { ...systolic, value: '' };
        expect(unfinished(built, { ...spec, conditions: [open] })).toBe(true);
        expect(unfinished(built, { ...spec, groups: [{ all: true, conditions: [open] }] })).toBe(true);
        expect(unfinished(built, { ...spec, conditions: [systolic] })).toBe(false);
    });

    it('writes nothing of it', () => {
        const open = { ...spec, conditions: [{ ...systolic, value: ' ' }] };
        expect(compose(built, open).aql).toBe(compose(built, spec).aql);
        const group = { all: false, conditions: [{ ...systolic, value: '' }] };
        expect(compose(built, { ...spec, groups: [group] }).aql).toBe(compose(built, spec).aql);
    });
});

describe('a query between the builder and the AQL page', () => {
    it('is there for the page it goes to, until that page took it', () => {
        const query = { ...compose(built, spec), template: built.id, spec };
        handOver('aql', query);
        expect(handedOver('build')).toBeNull();
        expect(handedOver('aql')).toBe(query);
        taken();
        expect(handedOver('aql')).toBeNull();
    });
});

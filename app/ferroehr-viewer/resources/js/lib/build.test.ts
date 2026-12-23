// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import type { Built } from '@/types/view';

import { compose, handedOver, handOver, taken, type Spec } from './build';

const bp = { rmType: 'OBSERVATION', archetypeId: 'openEHR-EHR-OBSERVATION.blood_pressure.v2', label: 'Blood pressure' };
const bw = { rmType: 'OBSERVATION', archetypeId: 'openEHR-EHR-OBSERVATION.body_weight.v2', label: 'Body weight' };

const built: Built = {
    id: 'Example vital signs.v1',
    composition: 'openEHR-EHR-COMPOSITION.encounter.v1',
    points: [
        {
            key: 'systolic',
            id: 'systolic',
            label: 'Systolic',
            rmType: 'DV_QUANTITY',
            root: bp,
            path: 'data[at0001]/events[at0006]/data[at0003]/items[at0004]/value',
            compared: 'magnitude',
            units: ['mm[Hg]'],
        },
        {
            key: 'weight',
            id: 'weight',
            label: 'Weight',
            rmType: 'DV_QUANTITY',
            root: bw,
            path: 'data[at0002]/events[at0003]/data[at0001]/items[at0004]/value',
            compared: 'magnitude',
            units: ['kg', '[lb_av]'],
        },
    ],
};

const spec: Spec = {
    shape: 'points',
    points: ['systolic'],
    conditions: [],
    all: true,
    groups: [],
    order: 'newest',
    limit: '100',
};

describe('compose', () => {
    it('writes the data points with their time and composition, newest first', () => {
        const composed = compose(built, {
            ...spec,
            conditions: [{ key: 'systolic', op: '>=', value: '140', unit: '' }],
        });
        expect(composed.aql).toBe(
            [
                'SELECT',
                '  c/context/start_time/value AS time,',
                '  o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude AS systolic,',
                '  o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude_status AS systolic_bound,',
                '  c/uid/value AS uid',
                'FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]',
                '  CONTAINS OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2]',
                'WHERE c/archetype_details/template_id/value = $template',
                '  AND o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude >= $v1',
                'ORDER BY c/context/start_time/value DESC',
                'LIMIT 100',
            ].join('\n'),
        );
        expect(composed.parameters).toEqual({ template: 'Example vital signs.v1', v1: '140' });
    });

    it('counts without an order or a limit, and contains two roots together', () => {
        const composed = compose(built, {
            ...spec,
            shape: 'count',
            all: false,
            conditions: [
                { key: 'systolic', op: '>', value: '140', unit: '' },
                { key: 'weight', op: '>', value: '90', unit: 'kg' },
            ],
        });
        expect(composed.aql).toBe(
            [
                'SELECT',
                '  COUNT(c/uid/value) AS n',
                'FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]',
                '  CONTAINS (OBSERVATION o[openEHR-EHR-OBSERVATION.blood_pressure.v2] AND OBSERVATION o2[openEHR-EHR-OBSERVATION.body_weight.v2])',
                'WHERE c/archetype_details/template_id/value = $template',
                '  AND (o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude > $v1 OR (o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude > $v2 AND o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/units = $v2_unit))',
            ].join('\n'),
        );
        expect(composed.parameters).toEqual({ template: 'Example vital signs.v1', v1: '140', v2: '90', v2_unit: 'kg' });
    });

    it('returns the EHRs once each and leaves out a condition without a value', () => {
        const composed = compose(built, {
            ...spec,
            shape: 'ehrs',
            conditions: [{ key: 'systolic', op: '>=', value: ' ', unit: '' }],
            limit: '',
        });
        expect(composed.aql).toBe(
            [
                'SELECT',
                '  DISTINCT e/ehr_id/value AS ehr_id',
                'FROM EHR e CONTAINS COMPOSITION c[openEHR-EHR-COMPOSITION.encounter.v1]',
                'WHERE c/archetype_details/template_id/value = $template',
            ].join('\n'),
        );
    });
});

describe('a data point with several units', () => {
    it('selects the unit beside the magnitude and its bound', () => {
        const { aql } = compose(built, { ...spec, points: ['weight'] });
        const value = 'o/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value';
        expect(aql).toContain(
            `  ${value}/magnitude AS weight,\n  ${value}/magnitude_status AS weight_bound,\n  ${value}/units AS weight_unit,`,
        );
    });
});

describe('a group of conditions', () => {
    const systolic = { key: 'systolic', op: '>=' as const, value: '140', unit: '' };

    it('is one condition beside the others, its values numbered on', () => {
        const composed = compose(built, {
            ...spec,
            shape: 'count',
            conditions: [systolic],
            groups: [
                {
                    all: false,
                    conditions: [
                        { ...systolic, op: '<', value: '90' },
                        { key: 'weight', op: '>', value: '120', unit: '' },
                    ],
                },
            ],
        });
        const magnitude = 'o/data[at0001]/events[at0006]/data[at0003]/items[at0004]/value/magnitude';
        expect(composed.aql).toContain(
            `  AND (${magnitude} >= $v1 AND (${magnitude} < $v2 OR ` +
                'o2/data[at0002]/events[at0003]/data[at0001]/items[at0004]/value/magnitude > $v3))',
        );
        expect(composed.parameters).toEqual({
            template: 'Example vital signs.v1',
            v1: '140',
            v2: '90',
            v3: '120',
        });
    });

    it('leaves out a group without a value, and brackets none of one condition', () => {
        const group = (value: string) => ({ all: false, conditions: [{ ...systolic, value }] });
        expect(compose(built, { ...spec, groups: [group('')] }).aql).toBe(compose(built, spec).aql);
        expect(compose(built, { ...spec, groups: [group('90')] }).aql).toBe(
            compose(built, { ...spec, conditions: [{ ...systolic, value: '90' }] }).aql,
        );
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

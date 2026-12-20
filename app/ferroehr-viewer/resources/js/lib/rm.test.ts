// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { compare, readComposition, valueText } from './rm';

/** An invented composition with one observation of two elements, one in a cluster. */
const document = JSON.stringify({
    _type: 'COMPOSITION',
    name: { _type: 'DV_TEXT', value: 'Vital signs' },
    archetype_node_id: 'openEHR-EHR-COMPOSITION.encounter.v1',
    archetype_details: {
        archetype_id: { value: 'openEHR-EHR-COMPOSITION.encounter.v1' },
        template_id: { value: 'example.vital_signs.v2' },
    },
    language: { code_string: 'en' },
    category: { _type: 'DV_CODED_TEXT', value: 'event' },
    composer: { _type: 'PARTY_IDENTIFIED', name: 'Sam Example' },
    context: { start_time: { value: '2026-12-18T10:42:00Z' }, setting: { value: 'secondary medical care' } },
    content: [
        {
            _type: 'OBSERVATION',
            name: { value: 'Pulse' },
            archetype_node_id: 'openEHR-EHR-OBSERVATION.pulse.v2',
            data: {
                events: [
                    {
                        data: {
                            items: [
                                {
                                    _type: 'ELEMENT',
                                    name: { value: 'Rate' },
                                    value: { _type: 'DV_QUANTITY', magnitude: 104, units: '/min' },
                                },
                                {
                                    _type: 'CLUSTER',
                                    name: { value: 'Device' },
                                    items: [
                                        {
                                            _type: 'ELEMENT',
                                            name: { value: 'Type' },
                                            value: { _type: 'DV_TEXT', value: 'Monitor' },
                                        },
                                    ],
                                },
                            ],
                        },
                    },
                ],
            },
        },
    ],
});

describe('readComposition', () => {
    it('reads the facts and each element of an entry by its cluster path', () => {
        const reading = readComposition(document);
        expect(reading.facts.template).toBe('example.vital_signs.v2');
        expect(reading.facts.composer).toBe('Sam Example');
        expect(reading.archetypes).toEqual(['openEHR-EHR-OBSERVATION.pulse.v2']);
        expect(reading.entries[0]?.lines).toEqual([
            { label: 'Rate', value: '104 /min' },
            { label: 'Device › Type', value: 'Monitor' },
        ]);
    });
});

describe('valueText', () => {
    it('writes an ordinal with its symbol and a proportion as a fraction', () => {
        expect(valueText({ _type: 'DV_ORDINAL', value: 2, symbol: { value: 'Moderate' } })).toBe('2 Moderate');
        expect(valueText({ _type: 'DV_PROPORTION', numerator: 1, denominator: 4 })).toBe('1/4');
    });
});

describe('compare', () => {
    it('pairs each label with its value before and after', () => {
        const after = readComposition(document);
        const changes = compare(null, after);
        expect(changes[0]).toEqual({ label: 'Pulse › Rate', before: null, after: '104 /min' });
    });
});

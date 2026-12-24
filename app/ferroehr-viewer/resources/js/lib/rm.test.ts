// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { magnitudeWriter } from './magnitude';
import { compare, readComposition, readStructure, valueText } from './rm';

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
        const reading = readComposition(document, {});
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
        expect(valueText({ _type: 'DV_ORDINAL', value: 2, symbol: { value: 'Moderate' } }, {})).toBe('2 Moderate');
        expect(valueText({ _type: 'DV_PROPORTION', numerator: 1, denominator: 4 }, {})).toBe('1/4');
        expect(valueText({ _type: 'DV_PROPORTION', type: 2, numerator: 45, denominator: 100 }, {})).toBe('45 %');
    });

    it('writes the bound of a quantity and of a count', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude_status: '<', magnitude: 5, units: 'mg/L' };
        expect(valueText(quantity, {})).toBe('< 5 mg/L');
        expect(valueText({ _type: 'DV_COUNT', magnitude_status: '~', magnitude: 40 }, {})).toBe('~ 40');
        expect(valueText({ ...quantity, magnitude_status: '=' }, {})).toBe('5 mg/L');
    });

    it('writes a magnitude with the decimals it was stated in', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude: 5, units: 'mg/L' };
        expect(valueText({ ...quantity, precision: 1 }, {})).toBe('5.0 mg/L');
        expect(valueText({ ...quantity, precision: -1 }, {})).toBe('5 mg/L');
        expect(valueText({ ...quantity, precision: 1 }, {}, magnitudeWriter('nl'))).toBe('5,0 mg/L');
        expect(valueText({ _type: 'DV_PROPORTION', precision: 1, type: 2, numerator: 45, denominator: 100 }, {})).toBe(
            '45.0 %',
        );
    });

    it('writes a UCUM unit by its print symbol, and any other by its code', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude: 37.2, units: 'Cel' };
        const symbols = { Cel: '°C' };
        expect(valueText(quantity, symbols)).toBe('37.2 °C');
        expect(valueText(quantity, {})).toBe('37.2 Cel');
        expect(valueText({ ...quantity, units_system: 'http://example.org' }, symbols)).toBe('37.2 Cel');
        expect(valueText({ ...quantity, units_display_name: 'degrees' }, symbols)).toBe('37.2 degrees');
    });

    it('writes an open interval by its comparison and a parsable by its value', () => {
        const five = { _type: 'DV_QUANTITY', magnitude: 5, units: 'mm' };
        expect(valueText({ _type: 'DV_INTERVAL', lower: five, upper_unbounded: true }, {})).toBe('≥ 5 mm');
        expect(valueText({ _type: 'DV_INTERVAL', upper: five, upper_included: false }, {})).toBe('< 5 mm');
        expect(valueText({ _type: 'DV_PARSABLE', value: 'x = 1', formalism: 'text/plain' }, {})).toBe('x = 1');
    });
});

describe('compare', () => {
    it('pairs each label with its value before and after', () => {
        const after = readComposition(document, {});
        const changes = compare(null, after);
        expect(changes[0]).toEqual({ label: 'Pulse › Rate', before: null, after: '104 /min' });
    });

    it('lists a repeated value on its own, so a change to the first is seen', () => {
        const reading = (first: string) => ({
            ...readComposition(document, {}),
            entries: [
                {
                    title: 'Body temperature',
                    archetype: null,
                    lines: [
                        { label: 'Temperature', value: first },
                        { label: 'Temperature', value: '37.4 °C' },
                    ],
                },
            ],
        });
        expect(compare(reading('37.2 °C'), reading('38.2 °C'))).toEqual([
            { label: 'Body temperature › Temperature', before: '37.2 °C', after: '38.2 °C' },
            { label: 'Body temperature › Temperature (2)', before: '37.4 °C', after: '37.4 °C' },
        ]);
    });
});

describe('readStructure', () => {
    it('reads every element of a tree, one in a cluster by its trail and one without a value by its null flavour', () => {
        const element = (name: string, rest: object) => ({ _type: 'ELEMENT', name: { value: name }, ...rest });
        const lines = readStructure(
            JSON.stringify({
                _type: 'ITEM_TREE',
                name: { value: 'Tree' },
                items: [
                    element('Practice', { value: { _type: 'DV_TEXT', value: 'Example practice' } }),
                    {
                        _type: 'CLUSTER',
                        name: { value: 'Import' },
                        items: [element('Batch', { value: { _type: 'DV_COUNT', magnitude: 7 } })],
                    },
                    element('Region', { null_flavour: { value: 'unknown' } }),
                ],
            }),
        );
        expect(lines).toEqual([
            { label: 'Practice', value: 'Example practice' },
            { label: 'Import › Batch', value: '7' },
            { label: 'Region', value: 'unknown' },
        ]);
    });
});

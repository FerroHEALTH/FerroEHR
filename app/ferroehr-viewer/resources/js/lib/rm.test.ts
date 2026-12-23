// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { magnitudeWriter } from './magnitude';
import { values as words } from '@/pages/Record/Composition.en';

import { compare, readComposition, valueNotes, valueText } from './rm';

/** The page's words and numbers in English. */
const by = { magnitude: magnitudeWriter('en'), yes: 'Yes', no: 'No' };
const how = { symbols: {}, words, by };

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
        const reading = readComposition(document, how);
        expect(reading.facts.template).toBe('example.vital_signs.v2');
        expect(reading.facts.composer).toBe('Sam Example');
        expect(reading.archetypes).toEqual(['openEHR-EHR-OBSERVATION.pulse.v2']);
        expect(reading.entries[0]?.lines).toEqual([
            { label: 'Rate', value: '104 /min', notes: [] },
            { label: 'Device › Type', value: 'Monitor', notes: [] },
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
        expect(valueText({ ...quantity, precision: 1 }, {}, { ...by, magnitude: magnitudeWriter('nl') })).toBe(
            '5,0 mg/L',
        );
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
        const after = readComposition(document, how);
        const changes = compare(null, after);
        expect(changes[0]).toEqual({ label: 'Pulse › Rate', before: null, after: '104 /min' });
    });

    it('lists a repeated value on its own, so a change to the first is seen', () => {
        const reading = (first: string) => ({
            ...readComposition(document, how),
            entries: [
                {
                    title: 'Body temperature',
                    archetype: null,
                    lines: [
                        { label: 'Temperature', value: first, notes: [] },
                        { label: 'Temperature', value: '37.4 °C', notes: [] },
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

// Each case follows the class text of RM 1.2.0 `data_types`, not what a fixture holds.
describe('each data type an element can hold', () => {
    const coded = (terminology: string, code: string) => ({
        terminology_id: { value: terminology },
        code_string: code,
    });
    const quantity = { _type: 'DV_QUANTITY', magnitude: 4, precision: 1, units: 'mmol/L' };
    const range = (lower: number, upper: number) => ({
        _type: 'DV_INTERVAL',
        lower: { ...quantity, magnitude: lower },
        upper: { ...quantity, magnitude: upper },
        lower_included: true,
        upper_included: true,
    });
    const text = (value: unknown) => valueText(value, {}, by);
    const notes = (value: unknown) => valueNotes(value, {}, words, by);

    it('writes a boolean as yes or no, never as nothing', () => {
        expect(text({ _type: 'DV_BOOLEAN', value: true })).toBe('Yes');
        expect(text({ _type: 'DV_BOOLEAN', value: false })).toBe('No');
        expect(valueText({ _type: 'DV_BOOLEAN', value: false }, {})).toBe('false');
    });

    it('writes a state, a paragraph and a time specification by their value', () => {
        const state = { _type: 'DV_STATE', value: { value: 'completed' }, is_terminal: true };
        expect(text(state)).toBe('completed');
        expect(notes(state)).toEqual(['Final state']);
        expect(text({ _type: 'DV_PARAGRAPH', items: [{ value: 'One.' }, { value: 'Two.' }] })).toBe('One.\nTwo.');
        const every = { _type: 'DV_PERIODIC_TIME_SPECIFICATION', value: { value: '[200004181100;200004181110]/(7d)' } };
        expect(text(every)).toBe('[200004181100;200004181110]/(7d)');
    });

    it('writes each limit of an interval as included, excluded or open', () => {
        const count = (magnitude: number) => ({ _type: 'DV_COUNT', magnitude });
        const interval = { _type: 'DV_INTERVAL', lower: count(5), upper: count(10) };
        expect(text({ ...interval, lower_included: true, upper_included: true })).toBe('5 – 10');
        expect(text({ ...interval, lower_included: false, upper_included: true })).toBe('> 5, ≤ 10');
        expect(text({ ...interval, lower_included: true, upper_included: false })).toBe('≥ 5, < 10');
        expect(text({ ...interval, upper: undefined, upper_unbounded: true, lower_included: false })).toBe('> 5');
    });

    it('writes a proportion as its kind presents it', () => {
        const proportion = (type: number, numerator: number, denominator: number) =>
            text({ _type: 'DV_PROPORTION', type, numerator, denominator });
        expect(proportion(0, 1, 128)).toBe('1/128');
        expect(proportion(1, 3, 1)).toBe('3');
        expect(proportion(2, 45, 100)).toBe('45 %');
        expect(proportion(3, 1, 2)).toBe('1/2');
        expect(proportion(4, 3, 2)).toBe('1 1/2');
        expect(proportion(4, 1, 2)).toBe('1/2');
    });

    it('writes the accuracy that was recorded, and none for an unknown one', () => {
        expect(text({ ...quantity, accuracy: 0.5, accuracy_is_percent: false })).toBe('4.0 mmol/L ± 0.5');
        expect(text({ ...quantity, accuracy: 5, accuracy_is_percent: true })).toBe('4.0 mmol/L ± 5 %');
        expect(text({ ...quantity, accuracy: -1 })).toBe('4.0 mmol/L');
        expect(text({ _type: 'DV_DATE', value: '2026-05-03', accuracy: { value: 'P2D' } })).toBe('2026-05-03 ± P2D');
    });

    it('keeps a partial date as it was recorded, with its status', () => {
        expect(text({ _type: 'DV_DATE', value: '2026-05', magnitude_status: '~' })).toBe('~ 2026-05');
    });

    it('says where a value lies to what is normal, and names every other range', () => {
        expect(
            notes({
                ...quantity,
                normal_status: coded('openehr_normal_statuses', 'LL'),
                normal_range: range(3.5, 5),
                other_reference_ranges: [{ meaning: { value: 'critical' }, range: range(2.5, 6.5) }],
            }),
        ).toEqual(['Abnormally low', 'Normal: 3.5 mmol/L – 5.0 mmol/L', 'critical: 2.5 mmol/L – 6.5 mmol/L']);
    });

    it('gives the code of a text, its mappings, its language and its link', () => {
        const pneumonia = {
            _type: 'DV_CODED_TEXT',
            value: 'Pneumonia',
            defining_code: { ...coded('SNOMED-CT', '233604007'), preferred_term: 'Pneumonia (disorder)' },
            mappings: [{ match: '>', target: coded('ICD10', 'J18') }],
            language: coded('ISO_639-1', 'en'),
            hyperlink: { value: 'https://example.org/p' },
        };
        expect(text(pneumonia)).toBe('Pneumonia');
        expect(notes(pneumonia)).toEqual([
            'SNOMED-CT 233604007 (Pneumonia (disorder))',
            'Broader term ICD10 J18',
            'Written in en',
            'Link https://example.org/p',
        ]);
        expect(notes({ _type: 'DV_CODED_TEXT', value: 'Sitting', defining_code: coded('local', 'at0005') })).toEqual(
            [],
        );
    });

    it('says whose identifier it is, what a file holds and how a text is written', () => {
        const id = { _type: 'DV_IDENTIFIER', id: '12', type: 'Order', issuer: 'City Lab', assigner: 'Example' };
        expect(notes(id)).toEqual(['Type Order', 'Issued by City Lab', 'Assigned by Example']);
        const file = {
            _type: 'DV_MULTIMEDIA',
            alternate_text: 'Chest X-ray',
            media_type: coded('IANA_media-types', 'image/png'),
            size: 2048,
            uri: { value: 'https://example.org/x.png' },
        };
        expect(text(file)).toBe('Chest X-ray');
        expect(notes(file)).toEqual(['image/png', '2,048 bytes', 'https://example.org/x.png']);
        expect(notes({ _type: 'DV_PARSABLE', value: 'x = 1', formalism: 'text/plain' })).toEqual([
            'Written as text/plain',
        ]);
        expect(text({ _type: 'DV_EHR_URI', value: 'ehr:/1' })).toBe('ehr:/1');
    });

    it('says why an element has no value, so a null flavour is never read as one', () => {
        const element = {
            _type: 'ELEMENT',
            name: { value: 'Weight' },
            null_flavour: { value: 'unknown' },
            null_reason: { value: 'patient was unconscious' },
        };
        const reading = readComposition(JSON.stringify({ content: [{ _type: 'EVALUATION', data: element }] }), how);
        expect(reading.entries[0]?.lines).toEqual([
            { label: 'Weight', value: 'Not recorded: unknown, patient was unconscious', notes: [] },
        ]);
    });
});

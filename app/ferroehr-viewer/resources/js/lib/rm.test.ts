// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync } from 'node:fs';

import { describe, expect, it } from 'vite-plus/test';

import { durationWriter } from './duration';
import { magnitudeWriter } from './magnitude';
import { recordedWriter } from './recorded';
import { values as words } from '@/pages/Record/Composition.en';

import { compare, readComposition, valueNotes, valueText, type Content } from './rm';

/** The page's words and numbers in English. */
const by = { magnitude: magnitudeWriter('en'), yes: 'Yes', no: 'No' };
const how = { words, by, when: (at: string) => at.slice(0, 16), lasts: durationWriter('en') };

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
        expect(valueText({ _type: 'DV_ORDINAL', value: 2, symbol: { value: 'Moderate' } })).toBe('2 Moderate');
        expect(valueText({ _type: 'DV_PROPORTION', numerator: 1, denominator: 4 })).toBe('1/4');
        expect(valueText({ _type: 'DV_PROPORTION', type: 2, numerator: 45, denominator: 100 })).toBe('45 %');
    });

    it('writes the bound of a quantity and of a count', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude_status: '<', magnitude: 5, units: 'mg/L' };
        expect(valueText(quantity)).toBe('< 5 mg/L');
        expect(valueText({ _type: 'DV_COUNT', magnitude_status: '~', magnitude: 40 })).toBe('~ 40');
        expect(valueText({ ...quantity, magnitude_status: '=' })).toBe('5 mg/L');
    });

    it('writes a magnitude with the decimals it was stated in', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude: 5, units: 'mg/L' };
        expect(valueText({ ...quantity, precision: 1 })).toBe('5.0 mg/L');
        expect(valueText({ ...quantity, precision: -1 })).toBe('5 mg/L');
        expect(valueText({ ...quantity, precision: 1 }, { ...by, magnitude: magnitudeWriter('nl') })).toBe('5,0 mg/L');
        expect(valueText({ _type: 'DV_PROPORTION', precision: 1, type: 2, numerator: 45, denominator: 100 })).toBe(
            '45.0 %',
        );
    });

    it('writes a unit by its own display name, else by its code', () => {
        const quantity = { _type: 'DV_QUANTITY', magnitude: 37.2, units: 'Cel' };
        expect(valueText(quantity)).toBe('37.2 Cel');
        expect(valueText({ ...quantity, units_display_name: 'degrees' })).toBe('37.2 degrees');
    });

    it('writes an open interval by its comparison and a parsable by its value', () => {
        const five = { _type: 'DV_QUANTITY', magnitude: 5, units: 'mm' };
        expect(valueText({ _type: 'DV_INTERVAL', lower: five, upper_unbounded: true })).toBe('≥ 5 mm');
        expect(valueText({ _type: 'DV_INTERVAL', upper: five, upper_included: false })).toBe('< 5 mm');
        expect(valueText({ _type: 'DV_PARSABLE', value: 'x = 1', formalism: 'text/plain' })).toBe('x = 1');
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
            content: [
                {
                    entry: {
                        title: 'Body temperature',
                        archetype: null,
                        lines: [
                            { label: 'Temperature', value: first, notes: [] },
                            { label: 'Temperature', value: '37.4 °C', notes: [] },
                        ],
                    },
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
    const text = (value: unknown) => valueText(value, by);
    const notes = (value: unknown) => valueNotes(value, words, by);

    it('writes a boolean as yes or no, never as nothing', () => {
        expect(text({ _type: 'DV_BOOLEAN', value: true })).toBe('Yes');
        expect(text({ _type: 'DV_BOOLEAN', value: false })).toBe('No');
        expect(valueText({ _type: 'DV_BOOLEAN', value: false })).toBe('false');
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
        expect(notes(file)).toEqual(['image/png, 2,048 bytes', 'https://example.org/x.png']);
        // The address in the CDR's object store says nothing to a reader.
        const kept = { ...file, uri: { value: 's3://media/9f86' } };
        expect(notes(kept)).toEqual(['image/png, 2,048 bytes']);
        expect(text({ ...kept, alternate_text: undefined })).toBe('image/png');
        expect(notes({ ...kept, alternate_text: undefined })).toEqual(['2,048 bytes']);
        expect(notes({ _type: 'DV_PARSABLE', value: 'x = 1', formalism: 'text/plain' })).toEqual([
            'Written as text/plain',
        ]);
        expect(text({ _type: 'DV_EHR_URI', value: 'ehr:/1' })).toBe('ehr:/1');
    });

    it('names an image the CDR keeps outside the document, and no other file', () => {
        const image = {
            _type: 'DV_MULTIMEDIA',
            media_type: coded('IANA_media-types', 'image/png'),
            uri: { value: 's3://media/9f86' },
        };
        const imageOf = (value: object) => {
            const items = [{ _type: 'ELEMENT', name: { value: 'Image' }, value }];
            const entry = { _type: 'EVALUATION', name: { value: 'Report' }, data: { _type: 'ITEM_TREE', items } };
            const read = readComposition(JSON.stringify({ _type: 'COMPOSITION', content: [entry] }), how);
            return read.content[0]?.entry?.lines[0]?.image;
        };
        expect(imageOf(image)).toBe('s3://media/9f86');
        expect(imageOf({ ...image, uri: { value: 'https://example.org/x.png' } })).toBeUndefined();
        expect(imageOf({ ...image, media_type: coded('IANA_media-types', 'application/pdf') })).toBeUndefined();
        expect(imageOf({ ...image, compression_algorithm: coded('openehr', 'gzip') })).toBeUndefined();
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

// Each case follows the class text of RM 1.2.0 `ehr` and `data_structures`, not what a fixture holds.
describe('what an entry says around its values', () => {
    const term = (code: string, value: string) => ({
        _type: 'DV_CODED_TEXT',
        value,
        defining_code: { terminology_id: { value: 'openehr' }, code_string: code },
    });
    const when = (value: string) => ({ _type: 'DV_DATE_TIME', value });
    const rate = {
        _type: 'ELEMENT',
        name: { value: 'Rate' },
        value: { _type: 'DV_QUANTITY', magnitude: 140, units: '/min' },
    };
    const read = (entry: object, around: object = {}) =>
        readComposition(
            JSON.stringify({
                language: { code_string: 'en' },
                content: [{ name: { value: 'E' }, ...entry }],
                ...around,
            }),
            how,
        );
    const said = (entry: object) => {
        const found = read(entry).entries[0];
        return Object.fromEntries(
            (found?.lines ?? []).map((line) => [line.label, [line.value, ...line.notes].join(' | ')]),
        );
    };
    const foetus = { _type: 'PARTY_RELATED', relationship: term('3', 'foetus') };

    it('says before the values that an entry is about another than the patient', () => {
        expect(read({ _type: 'OBSERVATION', subject: foetus }).entries[0]?.warnings).toEqual([
            'About foetus, not the patient',
        ]);
        expect(said({ _type: 'OBSERVATION', subject: foetus }).Subject).toBe('About foetus, not the patient');
        const unnamed = { _type: 'PARTY_IDENTIFIED' };
        expect(said({ _type: 'OBSERVATION', subject: unnamed }).Subject).toBe('About another person, not the patient');
    });

    it('says nothing of the subject when it is the patient', () => {
        expect(read({ _type: 'OBSERVATION', subject: { _type: 'PARTY_SELF' } }).entries[0]?.warnings).toEqual([]);
        const self = { _type: 'PARTY_RELATED', relationship: term('0', 'self'), name: 'Jordan Sample' };
        expect(read({ _type: 'OBSERVATION', subject: self }).entries[0]?.warnings).toEqual([]);
        const code = { terminology_id: { value: 'local' }, code_string: '0' };
        const elsewhere = { ...self, relationship: { value: 'zero', defining_code: code } };
        expect(read({ _type: 'OBSERVATION', subject: elsewhere }).entries[0]?.warnings).toHaveLength(1);
    });

    it('says what an interval sums up at its event and at each of its values', () => {
        const mean = {
            _type: 'INTERVAL_EVENT',
            name: { value: 'Any event' },
            time: when('2026-12-18T10:42:00Z'),
            width: { value: 'PT24H' },
            math_function: term('146', 'mean'),
            sample_count: 96,
            data: { items: [rate] },
        };
        expect(said({ _type: 'OBSERVATION', data: { events: [mean] } })).toEqual({
            'Any event': '2026-12-18T10:42 · Mean over 24 hours · 96 samples',
            Rate: '140 /min | Mean over 24 hours',
        });
        const actual = { ...mean, math_function: term('640', 'actual') };
        expect(said({ _type: 'OBSERVATION', data: { events: [actual] } }).Rate).toBe('140 /min');
    });

    it('names the state and the protocol, and the time a history is measured from', () => {
        const event = { time: when('2026-12-18T10:42:00Z'), data: { items: [rate] }, state: { items: [rate] } };
        const history = { origin: when('2026-12-18T10:00:00Z'), period: { value: 'PT5M' }, events: [event] };
        expect(said({ _type: 'OBSERVATION', data: history, protocol: { items: [rate] } })).toEqual({
            'Measured from': '2026-12-18T10:00',
            Every: '5 minutes',
            Time: '2026-12-18T10:42',
            Rate: '140 /min',
            'State of the patient › Rate': '140 /min',
            'Protocol › Rate': '140 /min',
        });
    });

    it('says before the values that an action was not carried out', () => {
        const action = (code: string, value: string) => ({
            _type: 'ACTION',
            time: { ...when('2026-12-18T10:42:00Z'), magnitude_status: '<' },
            ism_transition: {
                current_state: term(code, value),
                careflow_step: { value: 'Medication course cancelled' },
                transition: term('166', 'cancel'),
                reason: [{ value: 'Allergy' }],
            },
            instruction_details: {
                instruction_id: { id: { value: 'a::b::1' }, path: '/content[1]' },
                activity_id: 'x',
            },
        });
        expect(said(action('528', 'cancelled'))).toEqual({
            Time: '< 2026-12-18T10:42',
            State: 'Cancelled',
            Step: 'Medication course cancelled',
            Transition: 'cancel',
            Reason: 'Allergy',
            'Carries out': 'a::b::1 /content[1] x',
        });
        expect(read(action('528', 'cancelled')).entries[0]?.warnings).toEqual(['Cancelled']);
        expect(read(action('526', 'planned')).entries[0]?.warnings).toEqual(['Planned']);
        expect(read(action('532', 'completed')).entries[0]?.warnings).toEqual([]);
    });

    it('gives the words, the expiry and the timing of an instruction', () => {
        const activity = {
            _type: 'ACTIVITY',
            name: { value: 'Order' },
            action_archetype_id: '/.*/',
            timing: { _type: 'DV_PARSABLE', value: 'R3/PT8H', formalism: 'ISO8601' },
            description: { items: [rate] },
        };
        const order = {
            _type: 'INSTRUCTION',
            narrative: { _type: 'DV_TEXT', value: 'Three times a day' },
            expiry_time: when('2026-12-20T00:00:00Z'),
            activities: [activity],
        };
        expect(said(order)).toEqual({
            Instruction: 'Three times a day',
            Expires: '2026-12-20T00:00',
            'Order › Timing': 'R3/PT8H',
            'Order › Rate': '140 /min',
        });
    });

    // RM 1.2.0 `EVALUATION.time_asserted`: an absence is worth what its time says.
    it('says when an evaluation was last confirmed', () => {
        const evaluation = {
            _type: 'EVALUATION',
            time_asserted: when('2026-11-03T09:15:00Z'),
            data: { _type: 'ITEM_TREE', items: [rate] },
        };
        expect(said(evaluation)).toEqual({ 'Last confirmed': '2026-11-03T09:15', Rate: '140 /min' });
    });

    it('names who gave it, who took part, its guideline and a language of its own', () => {
        const entry = {
            _type: 'EVALUATION',
            language: { code_string: 'nl' },
            provider: { _type: 'PARTY_RELATED', relationship: term('10', 'mother'), name: 'Robin Sample' },
            other_participations: [
                {
                    function: { value: 'interpreter' },
                    performer: { name: 'Lee Example' },
                    mode: term('216', 'face-to-face'),
                },
            ],
            guideline_id: { id: { value: 'example-guideline' } },
            workflow_id: { id: { value: 'example-workflow' } },
        };
        expect(said(entry)).toEqual({
            'Information from': 'mother (Robin Sample)',
            interpreter: 'Lee Example | face-to-face',
            Guideline: 'example-guideline',
            Workflow: 'example-workflow',
            Language: 'nl',
        });
    });

    it('names the links of an entry and the system it came from', () => {
        const entry = {
            _type: 'EVALUATION',
            links: [{ meaning: { value: 'follow-up' }, type: { value: 'issue' }, target: { value: 'ehr:/1' } }],
            feeder_audit: {
                originating_system_audit: { system_id: 'lab.example', time: when('2026-12-18T10:42:00Z') },
                originating_system_item_ids: [{ id: 'L-12' }],
            },
        };
        expect(said(entry)).toEqual({
            Link: 'follow-up: ehr:/1 | issue',
            'Source system': 'lab.example, 2026-12-18T10:42 | L-12',
        });
    });

    it('gives the end, the place, the people and the other context of the encounter', () => {
        const context = {
            start_time: when('2026-12-18T10:00:00Z'),
            end_time: when('2026-12-18T10:42:00Z'),
            location: 'Ward 3',
            participations: [{ function: { value: 'nurse' }, performer: { name: 'Lee Example' } }],
            other_context: { items: [rate] },
        };
        const lines = read({ _type: 'EVALUATION' }, { context }).context.map((line) => [line.label, line.value]);
        expect(lines).toEqual([
            ['Location', 'Ward 3'],
            ['Start time', '2026-12-18T10:00'],
            ['End time', '2026-12-18T10:42'],
            ['Language', 'en'],
            ['nurse', 'Lee Example'],
            ['Rate', '140 /min'],
        ]);
    });

    // BASE 1.3.0 `Iso8601_date_time`: partial values, the compact form, a decimal comma.
    it('writes a time with the parts it has, and fails on none', () => {
        const forms = { hour: '{date}, {hour} h', hourAlone: '{hour} h', unreadable: '{text} (not a readable date)' };
        const recorded = { ...how, when: recordedWriter('en', 'Europe/Amsterdam', 'medium', forms).written };
        for (const [value, written] of [
            ['2026-05', 'May 2026'],
            ['2026-12-18T10+01:00', '18 Dec 2026, 10 h'],
            ['2026-12-18T10:42:00,5Z', '18 Dec 2026, 11:42'],
            ['20261218T104200Z', '18 Dec 2026, 11:42'],
            ['last summer', 'last summer (not a readable date)'],
        ] as const) {
            const event = { name: { value: 'Any event' }, time: when(value), data: { items: [rate] } };
            const document = {
                content: [{ _type: 'OBSERVATION', data: { events: [event] } }],
                context: { end_time: when(value) },
            };
            const reading = readComposition(JSON.stringify(document), recorded);
            expect(reading.entries[0]?.lines[0]?.value).toBe(written);
            expect(reading.context).toEqual([{ label: 'End time', value: written, notes: [], stored: value }]);
        }
    });

    it('shows a change of the subject, of the state and of the end between two versions', () => {
        const action = (code: string, subject: object, end: string) =>
            read(
                { _type: 'ACTION', subject, ism_transition: { current_state: term(code, '') } },
                { context: { end_time: when(end) } },
            );
        const patient = { _type: 'PARTY_SELF' };
        const changes = compare(
            action('532', patient, '2026-12-18T10:42:00Z'),
            action('528', foetus, '2026-12-18T11:00:00Z'),
        );
        expect(changes).toEqual([
            { label: 'E › State', before: 'Completed', after: 'Cancelled' },
            { label: 'E › Subject', before: null, after: 'About foetus, not the patient' },
            { label: 'End time', before: '2026-12-18T10:42', after: '2026-12-18T11:00' },
        ]);
    });
});

// A date or a time inside a value, as the page writes it and as it is stored.
describe('a dated value in the reading view', () => {
    const forms = (hour: string) => ({
        hour: `{date}, {hour} ${hour}`,
        hourAlone: `{hour} ${hour}`,
        unreadable: '{text} (?)',
    });
    const writing = (locale: string, hour: string) => {
        const writer = recordedWriter(locale, 'Europe/Amsterdam', 'medium', forms(hour));
        return { ...how, by: { ...by, date: writer.full, time: writer.clock }, when: writer.written };
    };
    const read = (value: object, words = writing('en', 'h')) =>
        readComposition(
            JSON.stringify({
                content: [
                    {
                        _type: 'EVALUATION',
                        name: { value: 'E' },
                        data: { items: [{ _type: 'ELEMENT', name: { value: 'When' }, value }] },
                    },
                ],
            }),
            words,
        );
    const line = (value: object, words = writing('en', 'h')) => read(value, words).entries[0]?.lines[0];

    it('is written out in the language of the page, with its bound and what is stored', () => {
        expect(line({ _type: 'DV_DATE', value: '2026-05', magnitude_status: '~' })).toMatchObject({
            value: '~ May 2026',
            stored: '~ 2026-05',
        });
        const value = { _type: 'DV_DATE_TIME', value: '2026-12-18T10+01' };
        expect(line(value)?.value).toBe('18 Dec 2026, 10 h');
        expect(line(value, writing('nl', 'uur'))?.value).toBe('18 dec 2026, 10 uur');
        expect(line({ _type: 'DV_TIME', value: '143007Z' })?.value).toBe('14:30:07 UTC');
        const interval = {
            _type: 'DV_INTERVAL',
            lower: { _type: 'DV_DATE', value: '2026-05' },
            upper: { _type: 'DV_DATE', value: '2026-06' },
        };
        expect(line(interval)).toMatchObject({ value: 'May 2026 – Jun 2026', stored: '2026-05 – 2026-06' });
        expect(line({ _type: 'DV_TEXT', value: '2026-05' })).toEqual({ label: 'When', value: '2026-05', notes: [] });
    });

    it('shows a change that reads the same and is stored otherwise', () => {
        const at = (value: string) => read({ _type: 'DV_DATE_TIME', value });
        expect(compare(at('2026-12-18T10:42:00Z'), at('2026-12-18T11:42:00+01:00'))).toEqual([
            {
                label: 'E › When',
                before: '18 Dec 2026, 11:42 (2026-12-18T10:42:00Z)',
                after: '18 Dec 2026, 11:42 (2026-12-18T11:42:00+01:00)',
            },
        ]);
    });

    it('stays as it is stored in a file', () => {
        expect(valueText({ _type: 'DV_DATE_TIME', value: '2026-12-18T10+01' })).toBe('2026-12-18T10+01');
    });
});

// RM 1.2.0 `ehr`, SECTION: "a heading in a heading structure", whose name is that heading.
describe('the sections of a composition', () => {
    const summary = readFileSync('../../corpus/templates/ckm/international-patient-summary.example.json', 'utf8');
    const reading = readComposition(summary, how);

    it('says under which heading each entry of the patient summary stands', () => {
        const under = (title: string) =>
            reading.entries.filter((entry) => entry.title === title).map((entry) => entry.within);
        expect(under('Problem/Diagnosis')).toEqual([
            ['Problem List'],
            ['Past History of Illnesses'],
            ['Functional Status'],
        ]);
        expect(under('Absence of information')).toEqual([
            ['Medication Summary'],
            ['Allergies & Intolerances'],
            ['Problem List'],
            ['Immunizations'],
            ['History of Procedures'],
        ]);
    });

    it('compares an entry moved to another heading as gone here and new there', () => {
        const stored = JSON.parse(summary) as { content: { name: { value: string }; items: unknown[] }[] };
        const at = (name: string) => stored.content.find((section) => section.name.value === name)?.items ?? [];
        at('Past History of Illnesses').push(...at('Problem List').splice(0, 1));
        const changed = compare(reading, readComposition(JSON.stringify(stored), how)).filter(
            (change) => change.before !== change.after,
        );
        expect(changed.length).toBeGreaterThan(1);
        expect(
            changed
                .filter((change) => change.after === null)
                .every((change) => change.label.startsWith('Problem List › Problem/Diagnosis › ')),
        ).toBe(true);
        expect(
            changed
                .filter((change) => change.before === null)
                .every((change) => change.label.startsWith('Past History of Illnesses › Problem/Diagnosis › ')),
        ).toBe(true);
    });

    const section = (name: string, items: object[], more: object = {}) => ({
        _type: 'SECTION',
        name: { value: name },
        items,
        ...more,
    });
    const read = (...content: object[]) => readComposition(JSON.stringify({ content }), how);

    it('keeps the nesting as it is stored, an empty section too', () => {
        const entry = { _type: 'EVALUATION', name: { value: 'Asthma' } };
        const names = (content: readonly Content[]): unknown[] =>
            content.map((one) => (one.section ? [one.section.title, names(one.section.content)] : one.entry.title));
        const found = read(section('History', [section('Lungs', [entry]), section('Heart', [])]), entry);
        expect(names(found.content)).toEqual([
            [
                'History',
                [
                    ['Lungs', ['Asthma']],
                    ['Heart', []],
                ],
            ],
            'Asthma',
        ]);
        expect(found.entries.map((one) => one.within)).toEqual([['History', 'Lungs'], []]);
    });

    it('shows the links and the source of a section, on the page and in a comparison', () => {
        const links = [{ meaning: { value: 'follow up' }, type: { value: 'issue' }, target: { value: 'ehr:/a' } }];
        const audit = { originating_system_audit: { system_id: 'gp.example' } };
        const found = read(section('Plan', [], { links, feeder_audit: audit }));
        expect(found.content[0]?.section?.lines).toEqual([
            { label: words.entry.linked, value: 'follow up: ehr:/a', notes: ['issue'] },
            { label: words.entry.source, value: 'gp.example', notes: [] },
        ]);
        expect(compare(null, found).map((change) => change.label)).toEqual([
            `Plan › ${words.entry.linked}`,
            `Plan › ${words.entry.source}`,
        ]);
    });
});

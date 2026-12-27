// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import type { FormField, FormInput, TemplateForm } from '@/types/view';

import { controlType, postedValues, startingSetting, startingValues, statedPrecision } from './form';

const input = (key: string, suffix: string | null, choices: string[] = []): FormInput => ({
    key,
    suffix,
    kind: suffix === 'magnitude' ? 'DECIMAL' : 'CODED_TEXT',
    choices: choices.map((value) => ({ value, label: value })),
});

const weight: FormField = {
    key: 'w',
    label: 'Weight',
    required: false,
    rmType: 'DV_QUANTITY',
    inputs: [input('w|magnitude', 'magnitude'), input('w|units', 'units', ['kg'])],
    status: input('w|magnitude_status', 'magnitude_status', ['<', '~']),
};

const form = (field: FormField): TemplateForm => ({
    template: 't',
    language: 'en',
    settings: ['225', '238'],
    groups: [{ key: 't/x', sections: [], name: 'g', archetype: null, required: true, fields: [field] }],
});

const stored = { 'w|magnitude': '71.5', 'w|units': 'kg', 'w|magnitude_status': '~' };

describe('the care setting of a new composition', () => {
    it('is picked by a person, unless the template allows one alone', () => {
        expect(startingSetting(form(weight))).toBe('');
        expect(startingSetting({ ...form(weight), settings: ['228'] })).toBe('228');
        expect(startingSetting({ ...form(weight), settings: [] })).toBe('');
    });
});

describe('the decimals of a typed number', () => {
    const taking = (min: number | null, max: number | null): FormField => ({
        ...weight,
        inputs: [
            input('w|magnitude', 'magnitude'),
            { ...input('w|units', 'units'), choices: [{ value: 'kg', label: 'kg', precision: { min, max } }] },
        ],
    });
    const stated = (field: FormField, text: string, mark = '.') =>
        statedPrecision(field, { 'w|magnitude': text, 'w|units': 'kg' }, mark);

    it('are what the value is stored with', () => {
        expect(stated(weight, '71.50')).toBe(2);
        expect(stated(weight, '71,5', ',')).toBe(1);
        expect(stated(weight, '71')).toBeNull();
        expect(stated(weight, '')).toBeNull();
    });

    it('keep to the template: a whole number is one, and too few state nothing', () => {
        expect(stated(taking(0, 0), '71')).toBe(0);
        expect(stated(taking(6, 6), '71.5')).toBeNull();
        expect(stated(taking(1, 2), '71.5')).toBe(1);
        expect(stated(taking(0, 1), '71.55')).toBeNull();
    });
});

describe('the precision of a proportion', () => {
    const share: FormField = {
        key: 'p',
        label: 'Share',
        required: false,
        rmType: 'DV_PROPORTION',
        inputs: [input('p|numerator', 'numerator'), input('p|denominator', 'denominator'), input('p|type', 'type')],
    };
    const stated = (numerator: string, denominator: string, type: string) =>
        statedPrecision(share, { 'p|numerator': numerator, 'p|denominator': denominator, 'p|type': type }, '.');

    it('is the one both its numbers have', () => {
        expect(stated('12.5', '400', '0')).toBeNull();
        expect(stated('12.5', '400.0', '0')).toBe(1);
    });

    it('is the numerator alone in a percentage', () => {
        expect(stated('7.50', '100', '2')).toBe(2);
    });
});

describe('the values of a form', () => {
    it('post what was stored when nobody touched them', () => {
        expect(postedValues(form(weight), startingValues(form(weight), stored))).toEqual(stored);
    });

    it('post a status the person took back as empty', () => {
        expect(postedValues(form(weight), { ...stored, 'w|magnitude_status': '' })).toEqual({
            ...stored,
            'w|magnitude_status': '',
        });
    });

    it('post no lone unit or status of an emptied quantity', () => {
        expect(postedValues(form(weight), { ...stored, 'w|magnitude': '' })).toEqual({});
    });

    it('start with the one kind a proportion allows and post it with its numbers alone', () => {
        const share: FormField = {
            key: 'p',
            label: 'Share',
            required: false,
            rmType: 'DV_PROPORTION',
            inputs: [
                input('p|numerator', 'numerator'),
                input('p|denominator', 'denominator'),
                input('p|type', 'type', ['2']),
            ],
        };
        const start = startingValues(form(share));
        expect(start).toEqual({ 'p|type': '2' });
        expect(postedValues(form(share), start)).toEqual({});
        const filled = { ...start, 'p|numerator': '40', 'p|denominator': '100' };
        expect(postedValues(form(share), filled)).toEqual(filled);
    });

    it('post nothing of a field the form cannot carry', () => {
        expect(postedValues(form({ ...weight, locked: { reason: 'part', texts: ['71.5', 'kg'] } }), stored)).toEqual(
            {},
        );
    });
});

describe('the control of a date and time', () => {
    it('is the one of the browser for an empty value and one it can hold', () => {
        expect(controlType('DATETIME', '')).toBe('datetime-local');
        expect(controlType('DATETIME', '2026-12-18T10:42')).toBe('datetime-local');
        expect(controlType('DATE', '2026-12-18')).toBe('date');
    });

    it('is a text one for a value the browser would show as empty', () => {
        expect(controlType('DATETIME', '2026-12-18T10:42:00Z')).toBe('text');
        expect(controlType('DATE', '2026-12')).toBe('text');
        expect(controlType('TIME', '10:42:00+01:00')).toBe('text');
    });
});

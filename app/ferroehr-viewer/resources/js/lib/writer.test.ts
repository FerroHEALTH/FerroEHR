// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { askedOf, PATIENT, pickedOf, writerText } from './writer';

const words = { patient: 'The patient', references: { PERSON: 'A person without a name' } };

describe('writerText', () => {
    it('names the patient, a representative by the relationship, and a professional by name', () => {
        expect(writerText({ patient: true, relationship: null, name: null, reference: null }, words)).toBe('The patient');
        expect(writerText({ patient: false, relationship: 'mother', name: 'Robin Sample', reference: null }, words)).toBe(
            'mother (Robin Sample)',
        );
        expect(writerText({ patient: false, relationship: 'mother', name: null, reference: null }, words)).toBe('mother');
        expect(writerText({ patient: false, relationship: null, name: 'Sam Example', reference: null }, words)).toBe('Sam Example');
    });

    it('says nothing of a composer the document leaves without a name', () => {
        expect(writerText({ patient: false, relationship: null, name: null, reference: null }, words)).toBe('');
        expect(writerText(null, words)).toBe('');
    });

    it('says what kind of party the document refers to without a name', () => {
        const writer = { patient: false, relationship: null, name: null };
        expect(writerText({ ...writer, reference: 'PERSON' }, words)).toBe('A person without a name');
        expect(writerText({ ...writer, reference: 'EXAMPLE' }, words)).toBe('EXAMPLE');
    });
});

describe('a composer filter', () => {
    it('keeps the patient apart from the names', () => {
        const asked = { composer: ['Sam Example'], patient: true };
        expect(pickedOf(asked)).toEqual([PATIENT, 'Sam Example']);
        expect(askedOf(pickedOf(asked))).toEqual(asked);
        expect(askedOf(['Sam Example'])).toEqual({ composer: ['Sam Example'], patient: false });
    });
});

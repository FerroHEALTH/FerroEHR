// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { askedOf, PATIENT, pickedOf, writerText } from './writer';

const words = { patient: 'The patient', references: { PERSON: 'A person without a name' } };

/** A composer the document gives nothing of. */
const unknown = { patient: false, relationship: null, name: null, reference: null };

describe('writerText', () => {
    it('names the patient, a representative by the relationship, and a professional by name', () => {
        expect(writerText({ ...unknown, patient: true }, words)).toBe('The patient');
        const mother = { ...unknown, relationship: 'mother' };
        expect(writerText({ ...mother, name: 'Robin Sample' }, words)).toBe('mother (Robin Sample)');
        expect(writerText(mother, words)).toBe('mother');
        expect(writerText({ ...unknown, name: 'Sam Example' }, words)).toBe('Sam Example');
    });

    it('says nothing of a composer the document leaves without a name', () => {
        expect(writerText(unknown, words)).toBe('');
        expect(writerText(null, words)).toBe('');
    });

    it('says what kind of party the document refers to without a name', () => {
        expect(writerText({ ...unknown, reference: 'PERSON' }, words)).toBe('A person without a name');
        expect(writerText({ ...unknown, reference: 'EXAMPLE' }, words)).toBe('EXAMPLE');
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

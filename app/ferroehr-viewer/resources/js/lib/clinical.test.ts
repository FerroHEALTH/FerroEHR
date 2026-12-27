// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import {
    aboutText,
    boundSide,
    flagOf,
    isActiveOrder,
    problemsIn,
    isOpenOrder,
    orderStatus,
    writtenAccuracy,
    writtenValue,
} from './clinical';
import { magnitudeWriter } from './magnitude';

const number = magnitudeWriter('nl');

describe('writtenValue', () => {
    it('writes the bound before the magnitude', () => {
        expect(writtenValue({ value: '7.5', bound: '<' }, number)).toBe('< 7,5');
        expect(writtenValue({ value: '7.5', bound: '=' }, number)).toBe('7,5');
        expect(writtenValue({ value: '7.5', bound: null }, number)).toBe('7,5');
    });

    it('writes the decimals the value was stated in', () => {
        expect(writtenValue({ value: '5.0', bound: '<', precision: 1 }, number)).toBe('< 5,0');
        expect(writtenValue({ value: '5.0', bound: '<', precision: null }, number)).toBe('< 5');
    });

    it('writes a proportion as a fraction, and a value that is no number as its text', () => {
        expect(writtenValue({ value: '1', over: '4' }, number)).toBe('1/4');
        expect(writtenValue({ value: null, text: 'Positive' }, number)).toBe('Positive');
        expect(writtenValue({ value: null, text: null }, number)).toBe('');
    });
});

describe('flagOf', () => {
    const range = { status: null, low: '3', high: '10' };

    it('flags a value outside the normal range it carries', () => {
        expect(flagOf({ ...range, value: '11' })).toBe('high');
        expect(flagOf({ ...range, value: '2' })).toBe('low');
        expect(flagOf({ ...range, value: '10' })).toBeNull();
    });

    it('flags a bounded value only when all it can be lies outside the range', () => {
        expect(flagOf({ ...range, value: '15', bound: '<' })).toBeNull();
        expect(flagOf({ ...range, value: '3', bound: '<' })).toBe('low');
        expect(flagOf({ ...range, value: '10', bound: '>' })).toBe('high');
        expect(flagOf({ ...range, value: '10', bound: '>=' })).toBeNull();
        expect(flagOf({ ...range, value: '2', bound: '>' })).toBeNull();
    });
});

describe('the limits and the accuracy a value carries', () => {
    it('flags a value on a limit the range leaves out', () => {
        const range = { status: null, low: '3', high: '10', lowExcluded: true, highExcluded: true };
        expect(flagOf({ ...range, value: '10' })).toBe('high');
        expect(flagOf({ ...range, value: '3' })).toBe('low');
        expect(flagOf({ ...range, value: '5' })).toBeNull();
    });

    it('writes the accuracy as a half range or in percent', () => {
        expect(writtenAccuracy({ value: '82', accuracy: { half: '0.5', percent: false } }, number)).toBe(' ± 0,5');
        expect(writtenAccuracy({ value: '82', accuracy: { half: '5.0', percent: true } }, number)).toBe(' ± 5 %');
        expect(writtenAccuracy({ value: '82', accuracy: null }, number)).toBe('');
    });
});

// RM 1.2.0 `ehr`: ENTRY.subject, INSTRUCTION.expiry_time and The Standard Instruction State Machine.
describe('where an order stands', () => {
    const now = '2026-12-18T12:00:00Z';
    const order = {
        about: null,
        composition: null,
        draft: null,
        medication: 'Amoxicillin',
        directions: null,
        route: null,
        start: null,
        stop: null,
        prescriber: null,
        expiry: null,
        narrative: null,
        state: null,
        sections: [],
    };
    const left = (code: string | null) => ({ ...order, state: { code, step: null, at: null, draft: null } });

    it('is what its latest step says, before its stop', () => {
        expect(orderStatus(order, now)).toBe('active');
        expect(orderStatus(left('528'), now)).toBe('cancelled');
        expect(orderStatus(left('531'), now)).toBe('aborted');
        expect(orderStatus(left('532'), now)).toBe('completed');
        expect(orderStatus(left('245'), now)).toBe('active');
        expect(orderStatus({ ...left('245'), stop: '2026-12-17T09:00:00Z' }, now)).toBe('stopped');
    });

    it('is expired past its expiry, and unknown when the record leaves it open', () => {
        expect(orderStatus({ ...order, expiry: '2026-12-17T09:00:00Z' }, now)).toBe('expired');
        expect(orderStatus({ ...order, expiry: '2026-12-19T09:00:00Z' }, now)).toBe('active');
        expect(orderStatus(left(null), now)).toBe('unknown');
    });

    it('ends with the last part its stop or its expiry states', () => {
        for (const [moment, over] of [
            ['2026-12-18T11:59', true],
            ['2026-12-18T12+01', true],
            ['2026-12-18T12:30:00+0100', true],
            ['2026-12-18', false],
            ['2026-12', false],
            ['2026-11', true],
        ] as const) {
            expect(orderStatus({ ...order, stop: moment }, now), moment).toBe(over ? 'stopped' : 'active');
            expect(orderStatus({ ...order, expiry: moment }, now), moment).toBe(over ? 'expired' : 'active');
        }
    });

    it('is unknown while its stop or its expiry cannot be read, and never active by silence', () => {
        expect(orderStatus({ ...order, stop: 'when better' }, now)).toBe('unknown');
        expect(orderStatus({ ...order, expiry: '2026-13' }, now)).toBe('unknown');
        expect(orderStatus({ ...left('528'), stop: 'when better' }, now)).toBe('cancelled');
        expect(isActiveOrder({ ...order, stop: 'when better' }, now)).toBe(false);
        expect(isOpenOrder({ ...order, stop: 'when better' }, now)).toBe(true);
    });

    it('keeps a halted order and one of unknown state open, and counts neither as active', () => {
        for (const code of ['527', '530', null]) {
            expect(isOpenOrder(left(code), now)).toBe(true);
            expect(isActiveOrder(left(code), now)).toBe(false);
        }
        expect(isOpenOrder(left('528'), now)).toBe(false);
    });

    it('takes no order and no problem of another person as the patient’s', () => {
        const about = { relationship: 'foetus', name: null };
        expect(isActiveOrder({ ...order, about }, now)).toBe(false);
        expect(isOpenOrder({ ...order, about }, now)).toBe(false);
        const problem = {
            about,
            composition: null,
            draft: null,
            name: 'Anaemia',
            terminology: null,
            code: null,
            onset: null,
            severity: null,
            recorder: null,
            resolved: null,
            standing: 'open' as const,
            sections: [],
        };
        const own = { ...problem, about: null };
        expect(problemsIn([problem, own], 'open')).toEqual([own]);
        // What is past without an end is no open problem and is not left out.
        const past = { ...own, standing: 'past' as const };
        expect(problemsIn([past], 'open')).toEqual([]);
        expect(problemsIn([past, own], 'history')).toEqual([past]);
        // A cancer that came back, or is in remission, is a current illness (#8398).
        for (const standing of ['relapsed', 'remission'] as const) {
            const back = { ...own, standing, resolved: '2021-08' };
            expect(problemsIn([back], 'open')).toEqual([back]);
            expect(problemsIn([back], 'ended')).toEqual([]);
        }
        const words = { about: 'About {who}, not the patient', another: 'another person' };
        expect(aboutText(about, words)).toBe('About foetus, not the patient');
        expect(aboutText({ relationship: 'foetus', name: 'Foetus 1' }, words)).toBe(
            'About foetus (Foetus 1), not the patient',
        );
        expect(aboutText({ relationship: null, name: null }, words)).toBe('About another person, not the patient');
    });
});

describe('boundSide', () => {
    it('reads every magnitude status of the Reference Model, and an absent one as measured', () => {
        const sides = ['<', '<=', '>', '>=', '~', '=', null].map(boundSide);
        expect(sides).toEqual(['under', 'under', 'over', 'over', 'about', undefined, undefined]);
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { flagOf, isActiveOrder, writtenValue } from './clinical';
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

describe('isActiveOrder', () => {
    const now = '2026-12-18T12:00:00Z';
    const order = (stop: string | null) => ({
        composition: null,
        medication: null,
        directions: null,
        route: null,
        start: null,
        stop,
        prescriber: null,
    });

    it('ends an order when the last part its stop states has passed', () => {
        expect(isActiveOrder(order(null), now)).toBe(true);
        expect(isActiveOrder(order('2026-12-18T11:59'), now)).toBe(false);
        expect(isActiveOrder(order('2026-12-18T12+01'), now)).toBe(false);
        expect(isActiveOrder(order('2026-12-18'), now)).toBe(true);
        expect(isActiveOrder(order('2026-12'), now)).toBe(true);
        expect(isActiveOrder(order('2026-11'), now)).toBe(false);
    });

    it('ends no order on a stop nobody can read', () => {
        expect(isActiveOrder(order('when better'), now)).toBe(true);
    });
});

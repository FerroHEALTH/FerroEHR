// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import {
    changeCode,
    changeErrors,
    decimalMark,
    flatLines,
    postedChange,
    replacedVersion,
    type StagedChange,
} from './contribution';
import type { FormField, FormInput } from '@/types/view';

/** An invented status change. */
const status: StagedChange = {
    id: 'change-1',
    kind: 'status',
    current: {
        version: '8849182c-82ad-4088-a07f-48ead4180515::example.cdr::3',
        number: 3,
        queryable: true,
        modifiable: true,
        hasSubject: true,
        namespace: 'example.mrn',
        otherDetails: null,
    },
    states: { state: 'read', value: { lifecycle: '532', nextStates: ['532', '553', '800'] } },
    lifecycle: '532',
    status: { queryable: false, modifiable: true, namespace: 'example.mrn', subject: '' },
};

/** An invented amendment of a composition whose template has no field. */
const amendment: StagedChange = {
    id: 'change-2',
    kind: 'version',
    form: { template: 'example.note.v1', language: 'en', settings: [], groups: [] },
    version: {
        uid: '8f1c2d3e-0a4b-4c5d-8e6f-7a8b9c0d1e2f::example.cdr::1',
        number: 1,
        name: 'Note',
        template: null,
        lifecycle: '553',
        nextStates: ['553', '532', '801'],
    },
    changeType: '250',
    lifecycle: '553',
    values: { 'note/unknown': 'x' },
};

/** A field of `rmType` whose inputs are `inputs`, each its suffix and its kind. */
function field(key: string, rmType: string, inputs: [string | null, FormInput['kind']][]): FormField {
    return {
        key,
        label: key,
        required: false,
        rmType,
        inputs: inputs.map(([suffix, kind]) => ({ key: suffix ? `${key}|${suffix}` : key, suffix, kind, choices: [] })),
    };
}

describe('the FLAT lines of a composition', () => {
    const weight = field('t/weight', 'DV_QUANTITY', [
        ['magnitude', 'DECIMAL'],
        ['units', 'CODED_TEXT'],
    ]);
    const lines = (fields: FormField[], values: Record<string, string>, locale: string) =>
        flatLines(
            {
                template: 't',
                language: 'en',
                settings: [],
                groups: [{ key: 't/x', sections: [], name: 'T', archetype: null, required: true, fields }],
            },
            values,
            decimalMark(locale),
        ).map(({ key, json }) => `${key}: ${json}`);

    it('hold a number as it is sent, in every language', () => {
        const kilos = (text: string) => ({ 't/weight|magnitude': text, 't/weight|units': 'kg' });
        const sent = ['t/weight|magnitude: 71.5', 't/weight|units: "kg"', 't/weight|precision: 1'];
        expect(lines([weight], kilos('71,5'), 'nl')).toEqual(sent);
        expect(lines([weight], kilos('71.5'), 'en')).toEqual(sent);
    });

    it('show a number of another notation as typed, since it is refused', () => {
        const typed = (text: string, locale: string) =>
            lines([weight], { 't/weight|magnitude': text, 't/weight|units': 'kg' }, locale)[0];
        expect(typed('71.5', 'nl')).toBe('t/weight|magnitude: "71.5"');
        expect(typed('1.234,5', 'nl')).toBe('t/weight|magnitude: "1.234,5"');
        expect(typed('71,5', 'en')).toBe('t/weight|magnitude: "71,5"');
    });

    it('write an ordinal by its code and a duration as one text', () => {
        const pain = field('t/pain', 'DV_ORDINAL', [[null, 'CODED_TEXT']]);
        const since = field('t/since', 'DV_DURATION', [
            ['day', 'INTEGER'],
            ['hour', 'INTEGER'],
            ['minute', 'INTEGER'],
        ]);
        const values = { 't/pain': 'at0005', 't/since|day': '2', 't/since|minute': '30' };
        expect(lines([pain, since], values, 'en')).toEqual(['t/pain|code: "at0005"', 't/since: "P2DT30M"']);
    });
});

describe('a staged change', () => {
    it('posts the version it replaces and only what its form holds', () => {
        expect(postedChange(status)).toEqual({
            kind: 'status',
            version: status.kind === 'status' ? status.current.version : null,
            lifecycle: '532',
            queryable: false,
            modifiable: true,
            namespace: 'example.mrn',
            subject: '',
        });
        expect(postedChange(amendment)).toEqual({
            kind: 'version',
            version: replacedVersion(amendment),
            changeType: '250',
            lifecycle: '553',
            values: {},
        });
    });

    it('is committed with the change type of its kind', () => {
        expect([status, amendment].map(changeCode)).toEqual(['251', '250']);
    });

    it('reads only its own errors, under the names of its own form', () => {
        const errors = { 'changes.1.values.note/text': 'choice', 'changes.11.start': 'start', version: 'stale' };
        expect(changeErrors(errors, 1)).toEqual({ 'values.note/text': 'choice' });
        expect(changeErrors(errors, 0)).toEqual({});
    });
});

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vite-plus/test';

import { TemplateFields } from '@/components/TemplateFields';
import type { FormField, FormGroup } from '@/types/view';

const rate: FormField = {
    key: 'r',
    label: 'Rate',
    required: false,
    rmType: 'DV_COUNT',
    inputs: [{ key: 'r', suffix: null, kind: 'INTEGER', choices: [] }],
};

/** The words of a card with `field`, its markup left out. */
function words(
    field: Partial<FormField>,
    values: Record<string, string> = {},
    group: Partial<FormGroup> = {},
    draft = false,
): string {
    const form = {
        template: 't',
        language: 'en',
        settings: [],
        groups: [{ name: 'Pulse', archetype: null, fields: [{ ...rate, ...field }], ...group }],
    };
    const markup = renderToStaticMarkup(
        <TemplateFields form={form} values={values} errors={{}} draft={draft} onChange={() => undefined} />,
    );
    const page = markup
        .replaceAll(/<[^>]*>/g, ' ')
        .replaceAll('&lt;', '<')
        .replaceAll('&gt;', '>');
    return page.replaceAll(/\s+/g, ' ').trim();
}

describe('a field of a stored version', () => {
    it('names what a new value drops', () => {
        expect(words({ goes: ['normal_status', 'mappings'] }, { r: '96' })).toContain(
            'A new value drops: normal status, term mappings.',
        );
    });

    it('says what goes and what stays once it is cleared', () => {
        const clearing = { parts: ['precision'], clusters: ['Character'], stays: 'Pulse' };
        expect(words({ clearing })).toContain(
            'Will be saved without this value. Pulse itself stays. Also goes: precision. ' +
                'Character goes too when nothing is left in it.',
        );
        expect(words({ clearing }, { r: '96' })).not.toContain('Will be saved without');
    });

    it('says that a required value cannot be left empty', () => {
        const required = words({
            required: true,
            mandatory: true,
            clearing: { parts: [], clusters: [], stays: 'Pulse' },
        });
        expect(required).toContain('This value is required, so it cannot be left empty.');
        expect(required).not.toContain('Will be saved without');
    });

    it('lets a draft leave a required value out, and no attribute of the reference model', () => {
        const clearing = { parts: [], clusters: [], stays: 'Pulse' };
        const element = { required: true, mandatory: true, clearing };
        expect(words(element, {}, {}, true)).toContain('Will be saved without this value.');
        expect(words({ mandatory: true }, {}, {}, true)).toContain('This value is required');
    });

    it('says when a required value may leave with its group', () => {
        const clearing = { parts: [], clusters: ['Character'], stays: 'Pulse' };
        expect(words({ required: true, clearing })).toContain(
            'The template asks for this value as long as Character holds anything.',
        );
    });

    it('shows a value the form cannot carry, with the reason', () => {
        expect(words({ locked: { reason: 'unlisted', texts: ['5.6', '[ft_i]'] } })).toContain(
            'Rate 5.6 [ft_i] The stored value is not in the list of the template. It stays as it is.',
        );
        expect(words({ locked: { reason: 'kind', texts: [] } })).toContain(
            'This form cannot write a value of this kind.',
        );
    });

    it('gives an element one kind of value at a time, in a new and a stored composition', () => {
        const other: FormField = {
            ...rate,
            key: 'o',
            rmType: 'DV_TEXT',
            inputs: [{ key: 'o', suffix: null, kind: 'TEXT', choices: [] }],
            otherKinds: ['r'],
        };
        const first: FormField = { ...rate, otherKinds: ['o'] };
        const words2 = (values: Record<string, string>, field: Partial<FormField> = {}) =>
            words({}, values, { fields: [{ ...first, ...field }, other] });
        const taken = 'This element has a value of another kind. Clear that one to fill this one.';
        expect(words2({})).toBe('Pulse Rate (whole number) Rate (text)');
        expect(words2({ r: '96' })).toBe(`Pulse Rate (whole number) Rate (text) ${taken}`);
        expect(words2({ o: 'fast' })).toBe(`Pulse Rate (whole number) ${taken} Rate (text)`);
        const locked = { reason: 'unlisted' as const, texts: ['96'] };
        expect(words2({}, { locked })).toContain('of another kind, which this form cannot change.');
        const stored = { mandatory: true, clearing: { parts: [], clusters: [], stays: 'Pulse' } };
        expect(words2({}, stored)).toContain('cannot be left empty');
        expect(words2({ o: 'fast' }, stored)).toBe('Pulse Rate (whole number) Rate (text)');
    });

    it('counts the stored values it does not show', () => {
        expect(words({}, {}, { more: 1 })).toContain('1 more stored value is not shown here. It stays as it is.');
        expect(words({}, {}, { more: 2 })).toContain('2 more stored values are not shown here.');
    });

    it('shows the status of a number as a choice', () => {
        const status = {
            key: 'r|magnitude_status',
            suffix: 'magnitude_status',
            kind: 'CODED_TEXT' as const,
            choices: ['<', '~'].map((value) => ({ value, label: value })),
        };
        expect(words({ status }, { r: '5', 'r|magnitude_status': '<' })).toContain('< less than');
    });
});

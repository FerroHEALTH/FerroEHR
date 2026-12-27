// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { type Block, blocksOf, refusedValues, startsOpen } from '@/lib/cards';
import type { FormField, FormGroup, FormSection, TemplateForm } from '@/types/view';

/** A field of the key `key` with one input per suffix of `suffixes`. */
function field(key: string, suffixes: (string | null)[] = [null]): FormField {
    const inputs = suffixes.map((suffix) => ({
        key: suffix === null ? key : `${key}|${suffix}`,
        suffix,
        kind: 'TEXT' as const,
        choices: [],
    }));
    return { key, label: key, required: false, rmType: 'DV_TEXT', inputs };
}

const problems: FormSection = { key: 't/problems', name: 'Problem List', required: true };
const results: FormSection = { key: 't/results', name: 'Results', required: false };
const laboratory: FormSection = { key: 't/results/laboratory', name: 'Laboratory', required: true };

/** An entry in `sections` with one field, whose key is the entry's name. */
function entry(name: string, sections: FormSection[], more: Partial<FormGroup> = {}): FormGroup {
    const key = `${sections.at(-1)?.key ?? 't'}/${name}`;
    return { key, sections, name, archetype: null, required: false, fields: [field(name)], ...more };
}

function form(...groups: FormGroup[]): TemplateForm {
    return { template: 't', language: 'en', settings: [], groups };
}

/** The names of `blocks`, those of a section with what stands in it. */
type Names = (string | [string, Names])[];
function names(blocks: Block[]): Names {
    return blocks.map((block) => ('section' in block ? [block.section.name, names(block.blocks)] : block.group.name));
}

describe('the entries of a form', () => {
    it('stand under their sections, as nested as the template has them', () => {
        const groups = [
            entry('context', []),
            entry('problem', [problems]),
            entry('exclusion', [problems]),
            entry('test', [results, laboratory]),
            entry('image', [results]),
        ];
        expect(names(blocksOf(groups))).toEqual([
            'context',
            ['Problem List', ['problem', 'exclusion']],
            ['Results', [['Laboratory', ['test']], 'image']],
        ]);
    });

    it('keep two sections of one name apart', () => {
        const again = { ...problems, key: 't/problems2' };
        expect(names(blocksOf([entry('one', [problems]), entry('two', [again])]))).toEqual([
            ['Problem List', ['one']],
            ['Problem List', ['two']],
        ]);
    });
});

describe('an entry starts folded', () => {
    it('when the template does not ask for it and it holds nothing', () => {
        const both = form(entry('asked', [problems], { required: true }), entry('other', [problems]));
        expect(startsOpen(both, {})).toEqual(['t/problems/asked']);
    });

    it('and open when it holds a value, typed or stored', () => {
        const locked = { reason: 'part' as const, texts: ['5.6'] };
        const held = form(
            entry('typed', []),
            entry('locked', [], { fields: [{ ...field('locked'), locked }] }),
            entry('more', [], { more: 1 }),
            entry('empty', []),
        );
        expect(startsOpen(held, { typed: 'yes', empty: ' ' })).toEqual(['t/typed', 't/locked', 't/more']);
    });

    it('when it is asked for in a section that is not there', () => {
        const asked = entry('asked', [results, laboratory], { required: true });
        const image = entry('image', [results]);
        expect(startsOpen(form(asked, image), {})).toEqual([]);
        expect(startsOpen(form(asked, image), { image: 'chest' })).toEqual([asked.key, image.key]);
    });
});

describe('the refused values of a form', () => {
    it('are listed in its order, each with its entry, its field and its control', () => {
        const coded = entry('coded', [problems], { fields: [field('first'), field('code', ['code', 'value'])] });
        const errors = { 'values.code|value': 'required', 'values.name': 'date', cdr: 'refused:422' };
        const refused = refusedValues(form(entry('name', []), coded), errors);
        expect(refused.map(({ group, field: of, suffix, code }) => [group.name, of.key, suffix, code])).toEqual([
            ['name', 'name', null, 'date'],
            ['coded', 'code', 'value', 'required'],
        ]);
        expect(refused.map(({ control, fold }) => [control, fold])).toEqual([
            ['field-0-0', 'entry-0'],
            ['field-1-1-1', 'entry-1'],
        ]);
    });

    it('lead to the number of a quantity, and to its unit where there is one to pick', () => {
        const weight = (units: string[]) => {
            const [number, unit] = field('weight', ['magnitude', 'units']).inputs;
            const choices = units.map((value) => ({ value, label: value }));
            return entry('weight', [], { fields: [{ ...field('weight'), inputs: [number!, { ...unit!, choices }] }] });
        };
        const led = (units: string[], suffix: string) =>
            refusedValues(form(weight(units)), { [`values.weight|${suffix}`]: 'decimal' }).map((one) => [
                one.control,
                one.suffix,
            ]);
        expect(led(['kg', 'g'], 'magnitude')).toEqual([['field-0-0', null]]);
        expect(led(['kg', 'g'], 'units')).toEqual([['field-0-0-unit', null]]);
        expect(led(['kg'], 'units')).toEqual([['field-0-0', null]]);
    });

    it('name a field refused as a whole at its first control', () => {
        const coded = entry('coded', [], { fields: [field('code', ['code', 'value'])] });
        const refused = refusedValues(form(coded), { 'values.code': 'locked' });
        expect(refused.map(({ control, code }) => [control, code])).toEqual([['field-0-0', 'locked']]);
    });
});

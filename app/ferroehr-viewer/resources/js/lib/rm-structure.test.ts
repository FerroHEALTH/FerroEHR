// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { values as words } from '@/pages/Record/Composition.en';

import { durationWriter } from './duration';
import { magnitudeWriter } from './magnitude';
import { readStructure } from './rm';

/** The page's words and numbers in English. */
const by = { magnitude: magnitudeWriter('en'), yes: 'Yes', no: 'No' };
const how = { symbols: {}, words, by, when: (at: string) => at.slice(0, 16), lasts: durationWriter('en') };

describe('readStructure', () => {
    it('reads every element of a tree, one in a cluster by its trail and one without a value by its null flavour', () => {
        const element = (name: string, rest: object) => ({ _type: 'ELEMENT', name: { value: name }, ...rest });
        const found = readStructure(
            JSON.stringify({
                _type: 'ITEM_TREE',
                name: { value: 'Tree' },
                items: [
                    element('Practice', { value: { _type: 'DV_TEXT', value: 'Example practice' } }),
                    {
                        _type: 'CLUSTER',
                        name: { value: 'Import' },
                        items: [element('Batch', { value: { _type: 'DV_COUNT', magnitude: 7 } })],
                    },
                    element('Region', { null_flavour: { value: 'unknown' } }),
                ],
            }),
            how,
        );
        expect(found.map(({ label, value }) => ({ label, value }))).toEqual([
            { label: 'Practice', value: 'Example practice' },
            { label: 'Import › Batch', value: '7' },
            { label: 'Region', value: 'Not recorded: unknown' },
        ]);
    });
});

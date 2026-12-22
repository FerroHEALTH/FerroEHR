// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vitest';

import { archetypeHref, lifecycleText, terminologyName } from './archetype';

describe('archetypeHref', () => {
    it('names the page and the file', () => {
        const id = 'openEHR-EHR-OBSERVATION.pulse.v2';
        expect(archetypeHref(id)).toBe(`/archetypes/${id}`);
        expect(archetypeHref(id, 'download')).toBe(`/archetypes/${id}/download`);
    });
});

describe('lifecycleText', () => {
    it('words a known state in any case and keeps an unknown one', () => {
        const words = { published: 'Published' };
        expect(lifecycleText('Published', words)).toBe('Published');
        expect(lifecycleText('AuthorDraft', words)).toBe('AuthorDraft');
    });
});

describe('terminologyName', () => {
    it('writes SNOMED CT as its owner does', () => {
        expect(terminologyName('SNOMED-CT')).toBe('SNOMED CT');
        expect(terminologyName('LOINC')).toBe('LOINC');
    });
});

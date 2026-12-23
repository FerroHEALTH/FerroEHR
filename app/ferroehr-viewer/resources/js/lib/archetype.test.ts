// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { archetypeHref, lifecycleText, previewArchetype, terminologyName } from './archetype';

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

describe('previewArchetype', () => {
    it('reads an ADL 1.4 source with its parent and its languages', () => {
        const source = `archetype (adl_version=1.4)
	openEHR-EHR-CLUSTER.example_bed-ward.v0
specialise
	openEHR-EHR-CLUSTER.example_bed.v0

concept
	[at0000.1]	-- Ward bed
language
	original_language = <[ISO_639-1::en]>
	translations = <
		["nl"] = <
			language = <[ISO_639-1::nl]>
		>
	>
description
	lifecycle_state = <"in_development">
definition
	CLUSTER[at0000.1] matches {*}
ontology
	term_definitions = <
		["nl"] = <
			items = <
				["at0000.1"] = <
					text = <"Afdelingsbed">
				>
			>
		>
		["en"] = <
			items = <
				["at0000.1"] = <
					text = <"Ward bed">
				>
			>
		>
	>`;
        expect(previewArchetype(source)).toEqual({
            archetypeId: 'openEHR-EHR-CLUSTER.example_bed-ward.v0',
            concept: 'Ward bed',
            lifecycle: 'in_development',
            parent: 'openEHR-EHR-CLUSTER.example_bed.v0',
            languages: ['en', 'nl'],
        });
    });

    it('reads an ADL 2 source by its root node', () => {
        const source = `archetype (adl_version=2.4.0; rm_release=1.1.0)
    openEHR-EHR-CLUSTER.example_bed.v1.0.0

language
    original_language = <[ISO_639-1::en]>

definition
    CLUSTER[id1] matches {    -- Bed
    }

terminology
    term_definitions = <
        ["en"] = <
            ["id1"] = <
                text = <"Bed">
            >
        >
    >`;
        expect(previewArchetype(source)).toEqual({
            archetypeId: 'openEHR-EHR-CLUSTER.example_bed.v1.0.0',
            concept: 'Bed',
            lifecycle: null,
            parent: null,
            languages: ['en'],
        });
    });

    it('finds no id in another text', () => {
        expect(previewArchetype('<template/>').archetypeId).toBeNull();
    });
});

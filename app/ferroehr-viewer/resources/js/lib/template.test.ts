// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, it } from 'vite-plus/test';

import { previewTemplate, sameArchetype, templateHref } from './template';

describe('templateHref', () => {
    it('encodes the id and names the view', () => {
        expect(templateHref('Example vital signs.v1')).toBe('/templates/Example%20vital%20signs.v1');
        expect(templateHref('Example vital signs.v1', 'source')).toBe('/templates/Example%20vital%20signs.v1/source');
    });
});

describe('previewTemplate', () => {
    it('reads an OPT for its id and its archetypes once each', () => {
        const opt = `<template><template_id><value>Example wound care.v1</value></template_id>
            <definition><archetype_id><value>openEHR-EHR-COMPOSITION.encounter.v1</value></archetype_id>
            <archetype_id><value>openEHR-EHR-OBSERVATION.wound.v1</value></archetype_id>
            <archetype_id><value>openEHR-EHR-OBSERVATION.wound.v1</value></archetype_id></definition></template>`;
        expect(previewTemplate(opt, '1.4')).toEqual({
            templateId: 'Example wound care.v1',
            archetypes: ['openEHR-EHR-COMPOSITION.encounter.v1', 'openEHR-EHR-OBSERVATION.wound.v1'],
        });
    });

    it('reads an ADL 2 template for its id and the other archetypes it names', () => {
        const adlt = `operational_template (adl_version=2.4; generated)
    openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0

definition
    COMPOSITION[id1] matches {
        content matches { use_archetype SECTION[id2, openEHR-EHR-SECTION.adhoc.v1] }
    }`;
        expect(previewTemplate(adlt, '2')).toEqual({
            templateId: 'openEHR-EHR-COMPOSITION.example_problem_list.v1.0.0',
            archetypes: ['openEHR-EHR-SECTION.adhoc.v1'],
        });
    });

    it('finds no id in a file of another kind', () => {
        expect(previewTemplate('not a template', '1.4')).toEqual({ templateId: null, archetypes: [] });
    });
});

describe('sameArchetype', () => {
    it('matches ids up to the major version', () => {
        expect(sameArchetype('openEHR-EHR-SECTION.adhoc.v1.0.0', 'openEHR-EHR-SECTION.adhoc.v1')).toBe(true);
        expect(sameArchetype('openEHR-EHR-SECTION.adhoc.v2', 'openEHR-EHR-SECTION.adhoc.v1')).toBe(false);
    });
});

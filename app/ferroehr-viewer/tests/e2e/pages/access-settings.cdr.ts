// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, post, put, type Answer } from '../answer.ts';

/** An EHR's access settings, below the root. */
const EHR_ACCESS = /extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access/;

/** The code system of the priority categories. */
const PRIORITY = 'http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs';

/** The CDR's category map: two categories hold a template of the CDR, the others none. */
const CATEGORIES = [
    ['Discharge-Reports', ['example.discharge_summary.v1']],
    ['Electronic-Dispensations', []],
    ['Electronic-Prescriptions', []],
    ['Laboratory-Reports', ['example.lab_report.v3']],
    ['Medical-Imaging', []],
    ['Patient-Summaries', []],
].map(([code, stored]) => ({ system: PRIORITY, code, templates: stored, archetypes: [], stored_templates: stored }));

/** A term of a code system, in canonical JSON. */
const term = (terminology: string, code: string) => ({
    _type: 'DV_CODED_TEXT',
    value: code,
    defining_code: {
        _type: 'CODE_PHRASE',
        terminology_id: { _type: 'TERMINOLOGY_ID', value: terminology },
        code_string: code,
    },
});

/** An access policy that marks the mental health notes as very restricted. */
const POLICY = {
    _type: 'ACCESS_POLICY',
    name: { _type: 'DV_TEXT', value: 'Example access policy' },
    archetype_node_id: 'openEHR-EHR-ACCESS_POLICY.controller.v1',
    controller: {
        _type: 'PARTY_REF',
        namespace: 'demographic',
        type: 'ORGANISATION',
        id: { _type: 'HIER_OBJECT_ID', value: '0190b3a2-5a3e-7c1d-9e2f-3b4c5d6e7f01' },
    },
    classifications: [
        {
            _type: 'ACCESS_CLASSIFICATION',
            name: { _type: 'DV_TEXT', value: 'Mental health' },
            archetype_node_id: 'at0002',
            data: { _type: 'ACCESS_DATA_SCOPE', templates: ['example.mental_health_note.v1'] },
            sensitivities: [term('HL7_Confidentiality', 'V')],
        },
    ],
    care_relationship_required: true,
    purpose_required: false,
};

/** A data scope of a coverage read, as far as the stub counts it. */
type Scope = { categories?: { value: string }[]; sensitivities?: unknown[] };

/** How many documents of the invented record the stub counts for `scope`. */
function held(scope: Scope): number {
    if (scope.sensitivities) return 1;
    return scope.categories?.some((one) => one.value === 'Laboratory-Reports') ? 4 : 0;
}

/** A record's access settings, their versions and a next version. */
export const answers: Answer[] = [
    get(EHR_ACCESS, fixture('ehr-access.json')),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/revision_history/, fixture('ehr-access-history.json')),
    put(EHR_ACCESS, done),
    get(
        'extensions/v1/access/categories',
        json({ version: 0, source: 'shipped', categories: CATEGORIES, unmapped_templates: [] }),
    ),
    get('extensions/v1/admin/access_policy', json(POLICY)),
    post(/extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access\/coverage/, ({ body }) => {
        const { scopes } = JSON.parse(body) as { scopes: Scope[] };
        return json({ compositions: 214, each: scopes.map(held), together: 0 });
    }),
    aql(
        "of the count of a record's documents of one kind",
        (q) => q.startsWith('SELECT COUNT(c/uid/value)') && q.includes('$ehr_id') && / = \$template\b/.test(q),
        json({ columns: [{ name: 'count' }], rows: [[3]] }),
    ),
];

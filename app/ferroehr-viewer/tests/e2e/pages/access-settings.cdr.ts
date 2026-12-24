// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

import { aql, done, fixture, get, json, put, read, type Answer } from '../answer.ts';

/** An EHR's access settings, below the root. */
const EHR_ACCESS = /extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access/;

/** A coded text of an invented terminology. */
const term = (value: string, code: string) => ({
    _type: 'DV_CODED_TEXT',
    value,
    defining_code: {
        _type: 'CODE_PHRASE',
        terminology_id: { _type: 'TERMINOLOGY_ID', value: 'example' },
        code_string: code,
    },
});

const access = read<{ settings: Record<string, unknown> }>('ehr-access.json');

/** The settings as the CDR answers them to the controller: with its marking and whom it keeps out. */
const controllers = {
    ...access,
    settings: {
        ...access.settings,
        marking: {
            _type: 'CONFIDENTIALITY_MARKING',
            confidentiality: term('restricted', 'R'),
            set_by: { _type: 'PARTY_IDENTIFIED', name: 'Example Hospital' },
            set_at: { _type: 'DV_DATE_TIME', value: '2026-12-01T09:00:00Z' },
        },
        exclusions: [
            {
                _type: 'ACCESS_DIRECTIVE',
                name: { _type: 'DV_TEXT', value: 'A relative on the staff' },
                archetype_node_id: 'at0003',
                kind: term('exclusion', 'exclusion'),
                effect: term('deny', 'deny'),
                applies_to: [
                    {
                        _type: 'ACCESS_ACTOR_SCOPE',
                        party: {
                            _type: 'PARTY_REF',
                            namespace: 'demographic',
                            type: 'PERSON',
                            id: { _type: 'HIER_OBJECT_ID', value: '4a1c7e52-0b3d-4f6a-9c2e-1d8b5a7f3e02' },
                        },
                    },
                ],
                emergency_override: true,
            },
        ],
    },
};

/** A record's access settings, their versions and a next version. */
export const answers: Answer[] = [
    get(EHR_ACCESS, json(controllers)),
    // One version of them.
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/ehr_access\/[^/]+/, json(controllers)),
    get(/extensions\/v1\/ehr\/[0-9a-f-]+\/versioned_ehr_access\/revision_history/, fixture('ehr-access-history.json')),
    aql(
        'of the state of a version of the access settings',
        (q) => q.includes('v/lifecycle_state') && q.includes('CONTAINS EHR_ACCESS a'),
        json({ q: '', rows: [['5b1e7c40-3d2a-4f68-9e15-7a2c8d4b6f90::example.cdr::2', '532']] }),
    ),
    put(EHR_ACCESS, done),
];
